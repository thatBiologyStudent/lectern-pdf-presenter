//! The notes file next to the PDF (plan.md §5): `talk.pdf` → `talk.notes.md`, Markdown
//! with one `##` section per logical slide:
//!
//! ```markdown
//! ## 3 · Introduction: Bone homeostasis
//! - Mention the **two cell types** first
//!
//! ## 4
//! Pause here for questions.
//!
//! ## 5, step 2 · Results
//! Only while the second overlay step is shown.
//! ```
//!
//! The heading holds the slide label (Beamer: the frame number; without labels the 1-based
//! page number) and, after ` · `, the slide's title (written by the editor, used to find
//! the slide again after the deck changed; not needed when writing by hand). A note belongs
//! to the whole slide (all its overlay steps); `, step n` after the label makes it the note
//! of the slide's n-th page only, shown instead of the slide's note there. Everything up
//! to the next `##` heading is the note; `##` inside a fenced code block doesn't count.
//! Text before the first section isn't kept (the app writes a `# Notes for talk.pdf` line
//! there).
//!
//! A note written in the app may contain `## ` lines of its own: they are saved with one
//! more leading space (` ## Heading`, still a heading in Markdown) so they don't start a
//! section, and the space is taken off again when reading. A code fence left open at the
//! end of a note is closed when saving, so it can't swallow the next section.
//!
//! The app saves the file with [`NotesFile::save_for`]: a temporary file next to it, then a
//! rename, so a crash or a full disk never leaves half a file.
//!
//! **After the deck changed** (slides inserted or removed, so labels shifted),
//! [`NotesFile::rematch`] puts notes back on the slide whose title they carry. A note whose
//! label is no longer in the deck is *orphaned*: it stays in the file unchanged and Prepare
//! mode lists it (move it to a slide, or delete it). A note that loses its place to a
//! better-matching one gets ` (orphaned)` after its label, so the two stay apart.

use std::path::{Path, PathBuf};

/// The note for one slide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideNote {
    /// Slide label (or 1-based page number).
    pub label: String,
    /// `Some(n)`: the note of the slide's n-th page (overlay step, 1-based) only.
    pub step: Option<u16>,
    /// The slide's title from the heading ("" if none).
    pub title: String,
    /// The note in Markdown, without leading and trailing blank lines.
    pub text: String,
}

/// All notes of a deck, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesFile {
    pub notes: Vec<SlideNote>,
}

/// The separator between label and title in a heading.
const SEPARATOR: &str = "·";
/// Between the label and the step number: `## 5, step 2`.
const STEP: &str = ", step ";

impl NotesFile {
    /// Reads the Markdown text. Never fails: anything that isn't a section is skipped.
    /// Sections with the same label are joined (blank line between).
    pub fn parse(text: &str) -> Self {
        let mut notes: Vec<SlideNote> = Vec::new();
        let mut current: Option<(SlideNote, Vec<&str>)> = None;
        let mut in_fence = false;
        let finish = |notes: &mut Vec<SlideNote>, (mut note, lines): (SlideNote, Vec<&str>)| {
            note.text = trim_blank_lines(&lines.join("\n"));
            match notes.iter_mut().find(|n| n.label == note.label && n.step == note.step) {
                Some(existing) => {
                    if !note.text.is_empty() {
                        if !existing.text.is_empty() {
                            existing.text.push_str("\n\n");
                        }
                        existing.text.push_str(&note.text);
                    }
                    if existing.title.is_empty() {
                        existing.title = note.title;
                    }
                }
                None => notes.push(note),
            }
        };
        for line in text.lines() {
            if is_fence(line) {
                in_fence = !in_fence;
            }
            if !in_fence
                && let Some(heading) = section_heading(line)
            {
                if let Some(done) = current.take() {
                    finish(&mut notes, done);
                }
                let (label, title) = match heading.split_once(SEPARATOR) {
                    Some((label, title)) => (label.trim(), title.trim()),
                    None => (heading.trim(), ""),
                };
                let (label, step) = match label.rsplit_once(STEP) {
                    Some((slide, n)) => match n.trim().parse::<u16>() {
                        Ok(n) if n >= 1 => (slide.trim(), Some(n)),
                        _ => (label, None),
                    },
                    None => (label, None),
                };
                if label.is_empty() {
                    continue; // "## · title" or "##": not a slide
                }
                current = Some((
                    SlideNote {
                        label: label.to_owned(),
                        step,
                        title: title.to_owned(),
                        text: String::new(),
                    },
                    Vec::new(),
                ));
                continue;
            }
            if let Some((_, lines)) = current.as_mut() {
                let line = line.trim_end_matches('\r');
                // ` ## x` in a note is a saved `## x` (see the module docs).
                let line = match line.strip_prefix(' ') {
                    Some(rest) if !in_fence && looks_like_section(rest) => rest,
                    _ => line,
                };
                lines.push(line);
            }
        }
        if let Some(done) = current.take() {
            finish(&mut notes, done);
        }
        Self { notes }
    }

    fn find(&self, label: &str, step: Option<u16>) -> Option<&SlideNote> {
        self.notes.iter().find(|n| n.label == label && n.step == step)
    }

    /// The note for slide `label` (`step: None`) or for one of its steps, if it has text.
    pub fn note(&self, label: &str, step: Option<u16>) -> Option<&str> {
        self.find(label, step).map(|n| n.text.as_str()).filter(|t| !t.is_empty())
    }

    /// The note for the whole slide `label`, if it has one with text.
    pub fn get(&self, label: &str) -> Option<&str> {
        self.note(label, None)
    }

    /// Sets the note for slide `label` (`step: None`) or one of its steps. A new section
    /// goes after the slide's other sections (or at the end). An empty text keeps the
    /// section; files are written without empty sections.
    pub fn set_note(&mut self, label: &str, step: Option<u16>, text: &str) {
        if let Some(note) = self.notes.iter_mut().find(|n| n.label == label && n.step == step) {
            text.clone_into(&mut note.text);
            return;
        }
        let at = self.notes.iter().rposition(|n| n.label == label).map_or(self.notes.len(), |i| i + 1);
        self.notes.insert(
            at,
            SlideNote {
                label: label.to_owned(),
                step,
                title: String::new(),
                text: text.to_owned(),
            },
        );
    }

    /// Sets the note for the whole slide `label`.
    #[cfg(test)]
    pub fn set(&mut self, label: &str, text: &str) {
        self.set_note(label, None, text);
    }

    /// The title stored with a note ("" if none).
    pub fn title(&self, label: &str, step: Option<u16>) -> &str {
        self.find(label, step).map_or("", |n| n.title.as_str())
    }

    /// Sets the title of a note (only if it has a section).
    pub fn set_title(&mut self, label: &str, step: Option<u16>, title: &str) {
        if let Some(note) = self.notes.iter_mut().find(|n| n.label == label && n.step == step) {
            title.clone_into(&mut note.title);
        }
    }

    /// Whether slide `label` has any note with text (its own or one of a step).
    pub fn has_any(&self, label: &str) -> bool {
        self.notes.iter().any(|n| n.label == label && !n.text.is_empty())
    }

    /// All notes, in file order.
    pub fn notes(&self) -> &[SlideNote] {
        &self.notes
    }

    /// Takes note `index` (from [`Self::notes`]) out of the file.
    pub fn remove(&mut self, index: usize) -> Option<SlideNote> {
        (index < self.notes.len()).then(|| self.notes.remove(index))
    }

    /// Notes with text whose label isn't one of the deck's `labels` (indices into
    /// [`Self::notes`]).
    pub fn orphans(&self, labels: &[String]) -> Vec<usize> {
        (0..self.notes.len())
            .filter(|&i| !self.notes[i].text.is_empty() && !labels.contains(&self.notes[i].label))
            .collect()
    }

    /// Puts notes back on their slide after the deck changed. `labels[s]` is the label
    /// slide `s`'s notes are filed under; `title_of(s)` its title (only asked when needed).
    ///
    /// A note with a stored title stays where its label is if that slide has the title;
    /// else it moves to the slide with that title (the nearest one if several have it).
    /// If no slide has it, it stays on its label (the slide's title was just changed),
    /// or is orphaned if the label is gone. When two notes end up on the same slide (and
    /// step), the one whose title matches keeps it; the other gets ` (orphaned)` after its
    /// label. Notes without a title (written by hand) never move. Returns one line per
    /// change, for the log.
    pub fn rematch(&mut self, labels: &[String], mut title_of: impl FnMut(usize) -> String) -> Vec<String> {
        let mut titles: Vec<Option<String>> = vec![None; labels.len()];
        let mut title = |s: usize| -> String { titles[s].get_or_insert_with(|| normalized(&title_of(s))).clone() };
        // Where each note goes, and whether its title matches there.
        let mut targets: Vec<Option<(usize, bool)>> = Vec::with_capacity(self.notes.len());
        for note in &self.notes {
            let own = labels.iter().position(|l| *l == note.label);
            let wanted = normalized(&note.title);
            if wanted.is_empty() || note.text.is_empty() {
                targets.push(own.map(|s| (s, false)));
                continue;
            }
            if let Some(s) = own
                && title(s) == wanted
            {
                targets.push(Some((s, true)));
                continue;
            }
            let near = own
                .or_else(|| note.label.parse::<usize>().ok().map(|n| n.saturating_sub(1)))
                .unwrap_or(0);
            let found = (0..labels.len()).filter(|&s| title(s) == wanted).min_by_key(|&s| s.abs_diff(near));
            targets.push(found.map(|s| (s, true)).or(own.map(|s| (s, false))));
        }
        // Who keeps a contested slide: the first note whose title matches, else the first.
        let mut losers = vec![false; self.notes.len()];
        for i in 0..self.notes.len() {
            let Some((s, matches)) = targets[i] else { continue };
            let rival = (0..i).find(|&j| {
                !losers[j] && targets[j].is_some_and(|(t, _)| t == s) && self.notes[j].step == self.notes[i].step
            });
            if let Some(j) = rival {
                let j_matches = targets[j].is_some_and(|(_, m)| m);
                if matches && !j_matches { losers[j] = true } else { losers[i] = true }
            }
        }
        let mut log = Vec::new();
        for i in 0..self.notes.len() {
            if let Some((s, _)) = targets[i]
                && !losers[i]
                && labels[s] != self.notes[i].label
            {
                log.push(format!(
                    "Note \"{}\" ({}) moved to slide {} (its title is there now)",
                    self.notes[i].label, self.notes[i].title, labels[s]
                ));
                labels[s].clone_into(&mut self.notes[i].label);
            }
        }
        for i in (0..self.notes.len()).filter(|&i| losers[i]) {
            let old = self.notes[i].label.clone();
            let step = self.notes[i].step;
            let free = |label: &str| {
                !labels.iter().any(|l| l == label) && !self.notes.iter().any(|n| n.label == label && n.step == step)
            };
            let mut label = format!("{old} (orphaned)");
            let mut n = 2;
            while !free(&label) {
                label = format!("{old} (orphaned {n})");
                n += 1;
            }
            log.push(format!(
                "Note \"{old}\" ({}) orphaned as \"{label}\": another note has that slide's title",
                self.notes[i].title
            ));
            self.notes[i].label = label;
        }
        log
    }

    /// How many slides have a note with text (a slide with step notes counts once).
    /// How many of the deck's slides (`labels`) have a note; orphaned notes don't count.
    pub fn count_on(&self, labels: &[String]) -> usize {
        labels
            .iter()
            .filter(|l| self.notes.iter().any(|n| !n.text.is_empty() && n.label == **l))
            .count()
    }

    pub fn count(&self) -> usize {
        let mut labels: Vec<&str> =
            self.notes.iter().filter(|n| !n.text.is_empty()).map(|n| n.label.as_str()).collect();
        labels.sort_unstable();
        labels.dedup();
        labels.len()
    }

    /// The Markdown text for the file (`pdf_name` goes into the first line). Slides without
    /// text are left out. Parsing the result gives the same notes back.
    pub fn to_markdown(&self, pdf_name: &str) -> String {
        let mut out = format!("# Notes for {pdf_name}\n");
        for note in self.notes.iter().filter(|n| !n.text.is_empty()) {
            out.push('\n');
            let step = note.step.map_or_else(String::new, |n| format!("{STEP}{n}"));
            if note.title.is_empty() {
                out.push_str(&format!("## {}{step}\n", note.label));
            } else {
                out.push_str(&format!("## {}{step} {SEPARATOR} {}\n", note.label, note.title));
            }
            let mut fence = false;
            for line in note.text.lines() {
                fence ^= is_fence(line);
                if !fence && looks_like_section(line) {
                    out.push(' ');
                }
                out.push_str(line);
                out.push('\n');
            }
            if fence {
                out.push_str("```\n");
            }
        }
        out
    }

    /// Writes the notes file of `pdf` (see [`path_for`]): first `talk.notes.md.tmp`, then
    /// renamed over the old file. Returns the file's path and the text written (to tell
    /// this save apart from changes made outside the app).
    pub fn save_for(&self, pdf: &Path) -> std::io::Result<(PathBuf, String)> {
        let path = path_for(pdf);
        let name = pdf.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let mut tmp = path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let text = self.to_markdown(&name);
        std::fs::write(&tmp, &text)?;
        if let Err(err) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        Ok((path, text))
    }

    /// Reads the notes file of `pdf`. `Ok(None)` if there is none.
    #[cfg(test)]
    pub fn load_for(pdf: &Path) -> std::io::Result<Option<(PathBuf, Self)>> {
        Ok(read_for(pdf)?.map(|text| (path_for(pdf), Self::parse(&text))))
    }
}

/// The text of `pdf`'s notes file. `Ok(None)` if there is none.
pub fn read_for(pdf: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path_for(pdf)) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// A title for comparing: words joined by single spaces, lower case.
pub fn normalized(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// `talk.pdf` → `talk.notes.md` in the same folder.
pub fn path_for(pdf: &Path) -> PathBuf {
    let stem = pdf.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    pdf.with_file_name(format!("{stem}.notes.md"))
}

/// The text after `## ` if `line` is a level-2 heading (not `###`).
fn section_heading(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("##")?;
    if rest.starts_with('#') {
        return None;
    }
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))
}

/// A line that opens or closes a fenced code block.
fn is_fence(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

/// A line that is a section heading once its leading spaces are gone: such lines in a
/// note get one more space when saved and lose one when read.
fn looks_like_section(line: &str) -> bool {
    section_heading(line.trim_start_matches(' ')).is_some()
}

/// Removes blank (whitespace-only) lines at the start and end.
fn trim_blank_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    match (first, last) {
        (Some(a), Some(b)) => lines[a..=b].join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = "\
# Notes for talk.pdf

Anything up here is not kept.

## 3 · Introduction: Bone homeostasis
- Mention the **two cell types** first
- Point at the figure

## 4
Pause here for questions.

### A heading inside the note
Still slide 4.
";

    #[test]
    fn parses_sections() {
        let f = NotesFile::parse(EXAMPLE);
        assert_eq!(f.notes.len(), 2);
        assert_eq!(f.notes[0].label, "3");
        assert_eq!(f.notes[0].title, "Introduction: Bone homeostasis");
        assert_eq!(f.get("3"), Some("- Mention the **two cell types** first\n- Point at the figure"));
        assert_eq!(f.notes[1].title, "");
        assert_eq!(
            f.get("4"),
            Some("Pause here for questions.\n\n### A heading inside the note\nStill slide 4.")
        );
        assert_eq!(f.get("5"), None);
        assert_eq!(f.count(), 2);
    }

    #[test]
    fn round_trip() {
        let f = NotesFile::parse(EXAMPLE);
        let text = f.to_markdown("talk.pdf");
        assert!(text.starts_with("# Notes for talk.pdf\n\n## 3 · Introduction: Bone homeostasis\n"));
        assert_eq!(NotesFile::parse(&text), f);
        assert_eq!(NotesFile::parse(&NotesFile::parse(&text).to_markdown("talk.pdf")), f);
    }

    #[test]
    fn odd_input() {
        // Windows line endings, no space after ·, a heading in a code block, an empty
        // section, a repeated label, "##" without a label, no notes at all.
        let text = "## 1·Title\r\nfirst\r\n\r\n```\r\n## 2 not a heading\r\n```\r\n## 2\r\n\r\n   \r\n\
                    ## 1\r\nmore for one\r\n##\r\nlost\r\n##no space either\r\n";
        let f = NotesFile::parse(text);
        assert_eq!(f.get("1"), Some("first\n\n```\n## 2 not a heading\n```\n\nmore for one"));
        assert_eq!(f.notes[0].title, "Title");
        assert_eq!(f.get("2"), None, "empty section");
        assert_eq!(f.count(), 1);
        assert_eq!(NotesFile::parse(""), NotesFile::default());
        assert_eq!(NotesFile::parse("just some text\n# A title\n").count(), 0);
        // Labels that aren't numbers (roman front matter) work the same.
        assert_eq!(NotesFile::parse("## iv\nroman").get("iv"), Some("roman"));
    }

    #[test]
    fn set_notes() {
        let mut f = NotesFile::parse(EXAMPLE);
        f.set("4", "changed");
        assert_eq!(f.get("4"), Some("changed"));
        f.set("7", "new slide");
        assert_eq!(f.notes.last().map(|n| n.label.as_str()), Some("7"));
        f.set("3", "");
        assert_eq!(f.get("3"), None);
        assert_eq!(f.count(), 2);
        assert!(!f.to_markdown("t.pdf").contains("## 3"), "empty notes aren't written");
    }

    fn labels(n: usize) -> Vec<String> {
        (1..=n).map(|i| i.to_string()).collect()
    }

    #[test]
    fn rematch_after_a_slide_was_inserted() {
        // Slide "New" inserted at 3: Intro, Methods, Results moved one label up.
        let titles = ["Title", "Agenda", "New", "Intro", "Methods", "Results"];
        let mut f = NotesFile::parse(
            "## 3 · Intro\nintro\n## 4 · Methods\nmethods\n## 4, step 2 · Methods\nstep\n\
             ## 5 · Results\nresults\n## 1\nhand-written, no title\n",
        );
        let log = f.rematch(&labels(6), |s| titles[s].to_owned());
        assert_eq!(log.len(), 4, "{log:?}");
        assert_eq!(f.get("4"), Some("intro"));
        assert_eq!(f.get("5"), Some("methods"));
        assert_eq!(f.note("5", Some(2)), Some("step"), "step notes move with their slide");
        assert_eq!(f.get("6"), Some("results"));
        assert_eq!(f.get("3"), None);
        assert_eq!(f.get("1"), Some("hand-written, no title"));
        assert!(f.orphans(&labels(6)).is_empty());
        // Nothing changed: nothing moves.
        assert!(f.rematch(&labels(6), |s| titles[s].to_owned()).is_empty());
    }

    #[test]
    fn rematch_after_a_slide_was_removed() {
        // Slide 3 "Intro" removed: Methods and Results moved one label down, 5 is gone.
        let titles = ["Title", "Agenda", "Methods", "Results"];
        let mut f = NotesFile::parse("## 3 · Intro\nintro\n## 4 · Methods\nmethods\n## 5 · Results\nresults\n");
        let log = f.rematch(&labels(4), |s| titles[s].to_owned());
        assert_eq!(f.get("3"), Some("methods"), "{log:?}");
        assert_eq!(f.get("4"), Some("results"));
        assert_eq!(f.get("3 (orphaned)"), Some("intro"), "lost its slide to Methods");
        let orphans = f.orphans(&labels(4));
        assert_eq!(orphans.len(), 1);
        assert_eq!(f.notes()[orphans[0]].title, "Intro");
        // The file keeps the orphan, and reading it again gives the same.
        let md = f.to_markdown("t.pdf");
        assert!(md.contains("## 3 (orphaned) · Intro\nintro\n"));
        let mut again = NotesFile::parse(&md);
        assert!(again.rematch(&labels(4), |s| titles[s].to_owned()).is_empty());
        assert_eq!(again, f);
        // If the slide comes back, so does the note.
        let restored = ["Title", "Agenda", "Intro", "Methods", "Results"];
        again.rematch(&labels(5), |s| restored[s].to_owned());
        assert_eq!(again.get("3"), Some("intro"));
        assert_eq!(again.get("4"), Some("methods"));
        assert_eq!(again.get("5"), Some("results"));
    }

    #[test]
    fn rematch_keeps_retitled_slides_and_orphans_missing_labels() {
        let mut f = NotesFile::parse("## 2 · Old title\nkept\n## 9 · Gone\nlost\n## 8\nno title\n");
        let titles = ["  title ", "New title"];
        assert!(f.rematch(&labels(2), |s| titles[s].to_owned()).is_empty());
        assert_eq!(f.get("2"), Some("kept"), "the slide's title changed: the note stays");
        let orphans: Vec<&str> = f.orphans(&labels(2)).iter().map(|&i| f.notes()[i].label.as_str()).collect();
        assert_eq!(orphans, ["9", "8"]);
        // Titles compare without case and extra spaces; the nearest of two slides wins.
        let mut f = NotesFile::parse("## 5 · Results\nr\n");
        let titles = ["Results", "x", "x", "x", "x", "x", "RESULTS  "];
        f.rematch(&labels(7), |s| titles[s].to_owned());
        assert_eq!(f.get("7"), Some("r"));
        let removed = f.remove(0).unwrap();
        assert_eq!(removed.text, "r");
        assert!(f.remove(0).is_none());
    }

    #[test]
    fn headings_inside_a_note_stay_in_it() {
        let mut f = NotesFile::default();
        let text = "# Start\n\n## A heading typed in the note\nmore text\n ## one space\n##\n```\n## in code\n```\nend";
        f.set("1", text);
        f.set("2", "next slide");
        let md = f.to_markdown("t.pdf");
        assert!(md.contains("\n ## A heading typed in the note\n"), "{md}");
        assert!(md.contains("\n  ## one space\n"));
        assert!(md.contains("\n ##\n"));
        assert!(md.contains("\n## in code\n"), "code is left alone");
        let back = NotesFile::parse(&md);
        assert_eq!(back.get("1"), Some(text), "round trip keeps the text exactly");
        assert_eq!(back.get("2"), Some("next slide"));
        assert_eq!(back.notes().len(), 2, "no extra sections");
        assert!(back.orphans(&labels(2)).is_empty());
        // The leading space doesn't change how the note looks.
        assert_eq!(super::super::markdown::parse(" ## x")[0].kind, super::super::markdown::Kind::Heading(2));
    }

    #[test]
    fn an_open_code_fence_is_closed_when_saving() {
        let mut f = NotesFile::default();
        f.set("1", "```\nnever closed");
        f.set("2", "second");
        let back = NotesFile::parse(&f.to_markdown("t.pdf"));
        assert_eq!(back.get("1"), Some("```\nnever closed\n```"));
        assert_eq!(back.get("2"), Some("second"), "the next section is still found");
    }

    #[test]
    fn step_notes() {
        let text = "## 5 · Results\nwhole slide\n\n## 5, step 2 · Results\nsecond step\n\n\
                    ## 6, step 1\nonly a step\n## 7, step x\nnot a step number\n## 8, step 0\nzero\n";
        let mut f = NotesFile::parse(text);
        assert_eq!(f.get("5"), Some("whole slide"));
        assert_eq!(f.note("5", Some(2)), Some("second step"));
        assert_eq!(f.note("5", Some(1)), None);
        assert_eq!(f.title("5", Some(2)), "Results");
        assert_eq!(f.get("6"), None);
        assert_eq!(f.note("6", Some(1)), Some("only a step"));
        assert!(f.has_any("6"));
        assert_eq!(f.get("7, step x"), Some("not a step number"), "kept as a label");
        assert_eq!(f.get("8, step 0"), Some("zero"));
        assert_eq!(f.count(), 4, "5 and 6 count once each, plus the two odd labels");
        // A new step note goes next to its slide's sections.
        f.set_note("5", Some(3), "third");
        assert_eq!(f.notes[2].step, Some(3));
        assert_eq!(f.notes[2].label, "5");
        let md = f.to_markdown("t.pdf");
        assert!(md.contains("## 5, step 2 · Results\nsecond step\n\n## 5, step 3\nthird\n"));
        assert_eq!(NotesFile::parse(&md), f, "round trip");
        // Step notes don't mix with the slide note.
        f.set_note("5", Some(2), "");
        assert_eq!(f.get("5"), Some("whole slide"));
        assert_eq!(f.note("5", Some(2)), None);
    }

    #[test]
    fn file_name_next_to_the_pdf() {
        assert_eq!(
            path_for(Path::new(r"C:\talks\Talk 1.pdf")),
            Path::new(r"C:\talks\Talk 1.notes.md")
        );
        assert_eq!(path_for(Path::new("deck.PDF")), Path::new("deck.notes.md"));
    }

    #[test]
    fn titles() {
        let mut f = NotesFile::parse(EXAMPLE);
        assert_eq!(f.title("3", None), "Introduction: Bone homeostasis");
        assert_eq!(f.title("4", None), "");
        f.set_title("4", None, "Questions");
        f.set_title("9", None, "no section, ignored");
        assert_eq!(f.title("4", None), "Questions");
        assert_eq!(f.title("9", None), "");
        assert!(f.to_markdown("t.pdf").contains("## 4 · Questions\n"));
    }

    #[test]
    fn save_is_atomic_and_round_trips() {
        let dir = std::env::temp_dir()
            .join("lectern-tests")
            .join(format!("save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("talk.pdf");
        let notes = dir.join("talk.notes.md");
        let tmp = dir.join("talk.notes.md.tmp");
        std::fs::write(&notes, "## 1\nold text that gets replaced\n").unwrap();

        let mut f = NotesFile::default();
        f.set("1", "first **note**");
        f.set("2", "");
        f.set("3", "third");
        f.set_title("3", None, "A · title with the separator");
        let (path, written) = f.save_for(&pdf).unwrap();
        assert_eq!(path, notes);
        assert!(!tmp.exists(), "temporary file renamed");
        let text = std::fs::read_to_string(&notes).unwrap();
        assert!(text.starts_with("# Notes for talk.pdf\n"));
        assert!(!text.contains("old text"));
        assert_eq!(text, written, "save_for returns what it wrote");
        let (_, back) = NotesFile::load_for(&pdf).unwrap().unwrap();
        assert_eq!(back.get("1"), Some("first **note**"));
        assert_eq!(back.get("3"), Some("third"));
        assert_eq!(back.title("3", None), "A · title with the separator");
        assert_eq!(back.count(), 2);

        // A failing write (the target is a folder) leaves no temporary file behind.
        let blocked = dir.join("blocked.pdf");
        std::fs::create_dir_all(dir.join("blocked.notes.md")).unwrap();
        assert!(f.save_for(&blocked).is_err());
        assert!(!dir.join("blocked.notes.md.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_and_present() {
        let dir = std::env::temp_dir().join("lectern-tests").join("sidecar");
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("deck.pdf");
        let _ = std::fs::remove_file(path_for(&pdf));
        assert!(NotesFile::load_for(&pdf).unwrap().is_none());
        std::fs::write(path_for(&pdf), "## 1\nhello\n").unwrap();
        let (path, notes) = NotesFile::load_for(&pdf).unwrap().unwrap();
        assert_eq!(path, dir.join("deck.notes.md"));
        assert_eq!(notes.get("1"), Some("hello"));
    }
}
