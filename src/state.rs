//! `AppState`: navigation, timer, blank/white/freeze (plan.md §3, §7).
//!
//! [`Navigation`]: which page the presenter and the audience see (step 18).
//! [`Timer`]: elapsed talk time (step 20).
//! [`Slides`]: pages grouped into logical slides by their labels (step 32).
//! Plain Rust without windows or PDFs (times are passed in), so every rule is unit-tested.

use std::time::{Duration, Instant};

use crate::input::Action;

/// What the audience sees instead of the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cover {
    /// The slide (no cover).
    #[default]
    None,
    Black,
    White,
}

impl Cover {
    /// Pressing B (or W) again uncovers; pressing the other one switches colour.
    pub fn toggle(self, wanted: Cover) -> Cover {
        if self == wanted { Cover::None } else { wanted }
    }

    /// Short text for the presenter view, `None` when the slide is shown.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Cover::None => None,
            Cover::Black => Some("BLACK"),
            Cover::White => Some("WHITE"),
        }
    }
}

/// Where the talk is: the presenter's page, and what the audience sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Navigation {
    page_count: u16,
    /// Pages grouped into logical slides (for Shift+→/← and the counter).
    slides: Slides,
    /// The page the presenter is on (0-based).
    current: u16,
    cover: Cover,
    /// Freeze: the audience keeps seeing this page while the presenter browses.
    frozen_on: Option<u16>,
}

impl Navigation {
    /// A deck with `page_count` pages, on the first page. (A PDF without pages is refused
    /// when opening; here it counts as one page so the rules stay simple.)
    #[cfg(test)]
    pub fn new(page_count: u16) -> Self {
        let page_count = page_count.max(1);
        Self::with_slides(Slides::per_page(page_count))
    }

    /// A deck whose pages are grouped into `slides` (from the page labels).
    pub fn with_slides(slides: Slides) -> Self {
        let slides = if slides.count() == 0 { Slides::per_page(1) } else { slides };
        Self {
            page_count: slides.page_count(),
            slides,
            current: 0,
            cover: Cover::None,
            frozen_on: None,
        }
    }

    pub fn page_count(&self) -> u16 {
        self.page_count
    }

    pub fn slides(&self) -> &Slides {
        &self.slides
    }

    /// The presenter's page (0-based).
    pub fn current(&self) -> u16 {
        self.current
    }

    /// The page on the beamer: the frozen page while frozen, otherwise the current one.
    pub fn audience_page(&self) -> u16 {
        self.frozen_on.unwrap_or(self.current)
    }

    pub fn cover(&self) -> Cover {
        self.cover
    }

    /// The page the audience is frozen on, if frozen.
    pub fn frozen_on(&self) -> Option<u16> {
        self.frozen_on
    }

    /// Moves to `page`, clamped to the deck. Returns whether the page changed.
    pub fn go_to(&mut self, page: i64) -> bool {
        let clamped = page.clamp(0, i64::from(self.page_count) - 1) as u16;
        let changed = clamped != self.current;
        self.current = clamped;
        changed
    }

    /// Applies a navigation or screen action. Returns whether anything visible changed;
    /// other actions (timer, windows, files) are not handled here and return `false`.
    pub fn apply(&mut self, action: Action) -> bool {
        let current = i64::from(self.current);
        match action {
            Action::NextPage => self.go_to(current + 1),
            Action::PreviousPage => self.go_to(current - 1),
            // Logical slides: the next slide's first page; the previous slide's last page
            // (fully built, as it was left). Nothing happens past either end.
            Action::NextSlide => {
                let slide = self.slides.slide_of(self.current);
                let next = self.slides.pages(slide + 1);
                !next.is_empty() && self.go_to(i64::from(next.start))
            }
            Action::PreviousSlide => {
                let slide = self.slides.slide_of(self.current);
                slide > 0 && self.go_to(i64::from(self.slides.pages(slide - 1).end) - 1)
            }
            Action::FirstPage => self.go_to(0),
            Action::LastPage => self.go_to(i64::MAX),
            Action::GoTo(page) => self.go_to(i64::from(page)),
            Action::Black => self.set_cover(self.cover.toggle(Cover::Black)),
            Action::White => self.set_cover(self.cover.toggle(Cover::White)),
            Action::Freeze => {
                self.frozen_on = match self.frozen_on {
                    Some(_) => None,
                    None => Some(self.current),
                };
                true
            }
            _ => false,
        }
    }

    /// The same place in the changed deck `slides` (hot reload): the presenter's page via
    /// [`Slides::same_place`] (`same_slide` tells whether a new slide is the current one,
    /// e.g. by title), the frozen page by label; black / white stays.
    pub fn reloaded(&self, slides: Slides, same_slide: impl FnMut(u16) -> bool) -> Self {
        let mut nav = Self::with_slides(slides);
        nav.current = self.slides.same_place(self.current, &nav.slides, same_slide);
        nav.frozen_on = self
            .frozen_on
            .map(|page| self.slides.same_place(page, &nav.slides, |_| false));
        nav.cover = self.cover;
        nav
    }

    /// Back to a plain view: no black/white screen, not frozen (start and end of a talk).
    pub fn reset_view(&mut self) {
        self.cover = Cover::None;
        self.frozen_on = None;
    }

    fn set_cover(&mut self, cover: Cover) -> bool {
        let changed = cover != self.cover;
        self.cover = cover;
        changed
    }
}

/// Whether the talk timer runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerState {
    /// Waiting for the first page change (or T).
    NotStarted,
    Running,
    Paused,
}

/// Elapsed talk time: starts on the first page change or with T, pauses and resumes with P
/// or a click, R resets it to zero (and it waits for the next page change again).
#[derive(Debug, Clone, Default)]
pub struct Timer {
    /// Time counted before the current run.
    banked: Duration,
    /// Running since then.
    running_since: Option<Instant>,
    started: bool,
}

impl Timer {
    pub fn state(&self) -> TimerState {
        match (self.started, self.running_since) {
            (false, _) => TimerState::NotStarted,
            (true, Some(_)) => TimerState::Running,
            (true, None) => TimerState::Paused,
        }
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        self.banked + self.running_since.map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
    }

    /// T: start, or resume if paused.
    pub fn start(&mut self, now: Instant) {
        self.started = true;
        if self.running_since.is_none() {
            self.running_since = Some(now);
        }
    }

    /// P or a click on the timer: pause when running, otherwise start / resume.
    pub fn toggle(&mut self, now: Instant) {
        match self.running_since.take() {
            Some(since) => self.banked += now.saturating_duration_since(since),
            None => self.start(now),
        }
    }

    /// R: back to zero, waiting for the next page change.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The talk moved to another page: starts the timer the first time.
    pub fn page_changed(&mut self, now: Instant) {
        if !self.started {
            self.start(now);
        }
    }
}

/// "4:05" under an hour, "1:02:03" from an hour on.
/// When the countdown changes colour: this long before the end (zero = never). Short
/// talks change earlier at the latest: yellow at a quarter, red at a tenth of the length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Warnings {
    pub soon: Duration,
    pub last: Duration,
}

impl Default for Warnings {
    fn default() -> Self {
        Self {
            soon: Duration::from_secs(300),
            last: Duration::from_secs(60),
        }
    }
}

/// How close a talk with a set length is to its end (colour of the countdown).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Normal,
    /// The last minutes ([`Warnings::soon`], default 5): yellow.
    Soon,
    /// The last minute ([`Warnings::last`]): red.
    Last,
    /// Over time: red, counting up with "+".
    Over,
}

/// The timer text for a talk of `length` after `elapsed`: the time left ("12:34",
/// rounded up so it shows "20:00" at the start and "0:01" in the last second), or
/// how far over ("+1:05").
pub fn countdown(elapsed: Duration, length: Duration, warn: Warnings) -> (String, Urgency) {
    if elapsed > length {
        return (format!("+{}", format_elapsed(elapsed - length)), Urgency::Over);
    }
    let left = length - elapsed;
    let shown = Duration::from_secs(left.as_secs() + u64::from(left.subsec_nanos() > 0));
    let within = |before: Duration, part: u32| !before.is_zero() && left <= before.min(length / part);
    let urgency = if within(warn.last, 10) {
        Urgency::Last
    } else if within(warn.soon, 4) {
        Urgency::Soon
    } else {
        Urgency::Normal
    };
    (format_elapsed(shown), urgency)
}

pub fn format_elapsed(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Zero-based page indices as one-based ranges for display: `[0, 1, 2, 4]` → "1–3 5".
/// Order and duplicates don't matter.
pub fn page_ranges(pages: &[u16]) -> String {
    let mut pages = pages.to_vec();
    pages.sort_unstable();
    pages.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < pages.len() {
        let start = pages[i];
        while i + 1 < pages.len() && pages[i + 1] == pages[i] + 1 {
            i += 1;
        }
        let end = pages[i];
        parts.push(match end - start {
            0 => format!("{}", start + 1),
            1 => format!("{} {}", start + 1, end + 1),
            _ => format!("{}–{}", start + 1, end + 1),
        });
        i += 1;
    }
    parts.join(" ")
}

/// Pages worth rendering ahead around `current` (0-based), most likely first: next,
/// previous, the one after next, the one before previous. Pages outside the document are
/// left out.
pub fn nearby_pages(current: u16, count: u16) -> Vec<u16> {
    let c = i32::from(current);
    [c + 1, c - 1, c + 2, c - 2]
        .into_iter()
        .filter(|&p| p >= 0 && p < i32::from(count))
        .map(|p| p as u16)
        .collect()
}

/// Longest talk length that can be set: 10 hours.
pub const MAX_TALK_SECONDS: u32 = 600 * 60;

/// A typed talk length in seconds: "20" (minutes), "7:30" (minutes:seconds), "1:05:00"
/// (hours:minutes:seconds). Spaces and a trailing "min" are allowed; empty or "0" is 0
/// (no limit). `None` if it can't be read. Capped at [`MAX_TALK_SECONDS`].
pub fn parse_talk_length(text: &str) -> Option<u32> {
    let text = text.trim().trim_end_matches("min").trim();
    if text.is_empty() {
        return Some(0);
    }
    let parts: Vec<&str> = text.split(':').map(str::trim).collect();
    let number = |s: &str| -> Option<u32> {
        (!s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let seconds = match parts.as_slice() {
        [m] => number(m)? * 60,
        [m, s] => {
            let s = number(s)?;
            if s >= 60 {
                return None;
            }
            number(m)? * 60 + s
        }
        [h, m, s] => {
            let (m, s) = (number(m)?, number(s)?);
            if m >= 60 || s >= 60 {
                return None;
            }
            number(h)? * 3600 + m * 60 + s
        }
        _ => return None,
    };
    Some(seconds.min(MAX_TALK_SECONDS))
}

/// A talk length for people: "20 min", "7:30 min", "no limit" for 0.
pub fn format_talk_length(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, 0) => "no limit".to_owned(),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m}:{s:02} min"),
    }
}

/// Pages grouped into logical slides (plan.md §6): Beamer gives every overlay page of a
/// frame the same page label, so consecutive pages with the same label are one slide.
/// Pages without a label are slides of their own (also the fallback for PDFs without
/// labels: every page is a slide).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slides {
    /// First page of each slide, ascending; starts with 0 (empty for an empty document).
    starts: Vec<u16>,
    page_count: u16,
    /// Each page's label (after the correction below), `None` = no label.
    labels: Vec<Option<String>>,
}

impl Slides {
    /// Groups pages by their labels. `notes_shape`: the pages look like slide + notes side
    /// by side or stacked (Beamer's `show notes on second screen`). Such decks, made with
    /// pgfpages, carry labels one lower than the frame number on every page but the first
    /// (frames `1 2 3 3 4` → labels `1 1 2 2 3`). That is recognised by the first two
    /// pages sharing a numeric label and corrected: the first page becomes a slide of its
    /// own and the other labels go up by one.
    pub fn from_labels(labels: &[Option<String>], notes_shape: bool) -> Self {
        let mut labels: Vec<Option<String>> = labels
            .iter()
            .map(|l| l.as_ref().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()))
            .collect();
        let number = |l: &Option<String>| l.as_deref().and_then(|s| s.parse::<u32>().ok());
        let lagging = notes_shape
            && labels.len() >= 2
            && labels[0] == labels[1]
            && labels.iter().all(|l| number(l).is_some());
        if lagging {
            for l in labels.iter_mut().skip(1) {
                *l = number(l).map(|n| (n + 1).to_string());
            }
        }
        let page_count = u16::try_from(labels.len()).unwrap_or(u16::MAX);
        labels.truncate(usize::from(page_count));
        let mut starts = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            let same_as_before = i > 0 && label.is_some() && *label == labels[i - 1];
            if !same_as_before {
                starts.push(i as u16);
            }
        }
        Self {
            starts,
            page_count,
            labels,
        }
    }

    /// Every page a slide of its own (no labels).
    pub fn per_page(page_count: u16) -> Self {
        Self {
            starts: (0..page_count).collect(),
            page_count,
            labels: vec![None; usize::from(page_count)],
        }
    }

    /// Number of logical slides.
    pub fn count(&self) -> u16 {
        self.starts.len() as u16
    }

    pub fn page_count(&self) -> u16 {
        self.page_count
    }

    /// Whether some slide has more than one page (overlays).
    pub fn has_overlays(&self) -> bool {
        self.count() < self.page_count
    }

    /// Where `page` is: slide `n` of `count`, overlay `step` of `steps` (all 1-based).
    pub fn position(&self, page: u16) -> SlidePosition {
        let slide = self.slide_of(page);
        let pages = self.pages(slide);
        SlidePosition {
            slide: slide + 1,
            count: self.count(),
            step: page.saturating_sub(pages.start) + 1,
            steps: pages.len() as u16,
        }
    }

    /// The page the "Next" preview shows when the presenter is on `page`: the next page,
    /// or with [`NextPreview::Slide`] the next slide's last page (fully built). `None` at
    /// the end.
    pub fn next_preview(&self, page: u16, mode: NextPreview) -> Option<u16> {
        match mode {
            NextPreview::Page => page.checked_add(1).filter(|&p| p < self.page_count),
            NextPreview::Slide => {
                let next = self.pages(self.slide_of(page) + 1);
                (!next.is_empty()).then(|| next.end - 1)
            }
        }
    }

    /// The slide (0-based) that `page` belongs to.
    pub fn slide_of(&self, page: u16) -> u16 {
        let i = self.starts.partition_point(|&start| start <= page);
        i.saturating_sub(1) as u16
    }

    /// The pages of `slide` (0-based); empty if there is no such slide.
    pub fn pages(&self, slide: u16) -> std::ops::Range<u16> {
        let Some(&start) = self.starts.get(usize::from(slide)) else {
            return 0..0;
        };
        let end = self
            .starts
            .get(usize::from(slide) + 1)
            .copied()
            .unwrap_or(self.page_count);
        start..end
    }

    /// Where `page` of this (old) deck is in the changed deck `new` (hot reload), at the
    /// same overlay step (or the slide's last). First guess: the slide with the same label
    /// (the nearest if several), else the same slide number. Beamer labels are frame
    /// numbers, which shift when a frame is inserted or removed before, so the slides are
    /// then searched outward from the guess for one `same_slide` accepts (the caller
    /// compares titles); the guess stays if none is.
    pub fn same_place(&self, page: u16, new: &Slides, mut same_slide: impl FnMut(u16) -> bool) -> u16 {
        if new.count() == 0 {
            return 0;
        }
        let slide = self.slide_of(page);
        let pages = self.pages(slide);
        let step = page.saturating_sub(pages.start);
        let guess = self
            .label(pages.start)
            .and_then(|l| {
                (0..new.count())
                    .filter(|&s| new.label(new.pages(s).start) == Some(l))
                    .min_by_key(|&s| s.abs_diff(slide))
            })
            .unwrap_or_else(|| slide.min(new.count() - 1));
        let count = i32::from(new.count());
        let found = (0..count)
            .flat_map(|d| [i32::from(guess) + d, i32::from(guess) - d - 1])
            .filter(|&s| (0..count).contains(&s))
            .map(|s| s as u16)
            .find(|&s| same_slide(s));
        let target = new.pages(found.unwrap_or(guess));
        (target.start + step).min(target.end - 1)
    }

    /// Page `page`'s label, if it has one (corrected for notes decks, see `from_labels`).
    pub fn label(&self, page: u16) -> Option<&str> {
        self.labels.get(usize::from(page))?.as_deref()
    }
}

/// Where a page is among the logical slides (1-based), for the counter
/// `Slide 7/24 (2/3)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlidePosition {
    pub slide: u16,
    pub count: u16,
    /// Overlay step within the slide, and how many it has.
    pub step: u16,
    pub steps: u16,
}

impl SlidePosition {
    /// "Slide 7/24 (2/3)"; without "(…)" for a slide of one page.
    pub fn text(self) -> String {
        if self.steps > 1 {
            format!("Slide {}/{} ({}/{})", self.slide, self.count, self.step, self.steps)
        } else {
            format!("Slide {}/{}", self.slide, self.count)
        }
    }
}

/// What the presenter's "Next" preview shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NextPreview {
    /// The next page (the next overlay step).
    #[default]
    Page,
    /// The next logical slide, fully built (its last page).
    Slide,
}

/// Whether a page of `width × height` looks like Beamer's slide + notes on one page:
/// side by side (2:1 or wider) or stacked (taller than wide). Step 34 refines this.
pub fn notes_shape(width: f32, height: f32) -> bool {
    width > 0.0 && height > 0.0 && (width / height >= 2.5 || height / width >= 1.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(list: &[&str]) -> Vec<Option<String>> {
        list.iter()
            .map(|s| (!s.is_empty()).then(|| (*s).to_owned()))
            .collect()
    }

    #[test]
    fn slides_from_beamer_labels() {
        // The overlay test deck: 6 frames, 12 pages.
        let s = Slides::from_labels(
            &labels(&["1", "2", "2", "2", "3", "4", "4", "5", "5", "5", "5", "6"]),
            false,
        );
        assert_eq!(s.count(), 6);
        assert_eq!(s.pages(0), 0..1);
        assert_eq!(s.pages(1), 1..4);
        assert_eq!(s.pages(4), 7..11);
        assert_eq!(s.pages(5), 11..12);
        assert_eq!(s.pages(6), 0..0);
        let slide_of: Vec<u16> = (0..12).map(|p| s.slide_of(p)).collect();
        assert_eq!(slide_of, [0, 1, 1, 1, 2, 3, 3, 4, 4, 4, 4, 5]);
        assert_eq!(s.label(3), Some("2"));
    }

    #[test]
    fn slides_without_labels() {
        // No labels at all: every page is a slide.
        let s = Slides::from_labels(&labels(&["", "", ""]), false);
        assert_eq!(s.count(), 3);
        assert_eq!(s.slide_of(2), 2);
        assert_eq!(s.label(0), None);
        // Unique labels (roman front matter, then numbers): every page too.
        let s = Slides::from_labels(&labels(&["i", "ii", "1", "2"]), false);
        assert_eq!(s.count(), 4);
        // Unlabelled pages between labelled ones are slides of their own, even next to
        // each other; whitespace-only labels count as none.
        let s = Slides::from_labels(&labels(&["1", "1", "", " ", "2"]), false);
        assert_eq!(s.count(), 4);
        assert_eq!(s.pages(0), 0..2);
        // Empty document.
        let s = Slides::from_labels(&[], false);
        assert_eq!(s.count(), 0);
        assert_eq!(s.slide_of(0), 0);
        assert_eq!(s.pages(0), 0..0);
    }

    #[test]
    fn notes_deck_labels_are_corrected() {
        // The notes test deck: frames 1 2 3 3 4, but pgfpages wrote 1 1 2 2 3.
        let written = labels(&["1", "1", "2", "2", "3"]);
        let s = Slides::from_labels(&written, true);
        assert_eq!(s.count(), 4);
        assert_eq!(s.pages(2), 2..4);
        let fixed: Vec<Option<&str>> = (0..5).map(|p| s.label(p)).collect();
        assert_eq!(fixed, [Some("1"), Some("2"), Some("3"), Some("3"), Some("4")]);
        // Not a notes shape: taken as written (the first frame has two overlay pages).
        assert_eq!(Slides::from_labels(&written, false).count(), 3);
        // A notes deck whose labels don't start with a repeat is left alone.
        let s = Slides::from_labels(&labels(&["1", "2", "2", "3"]), true);
        assert_eq!(s.count(), 3);
        assert_eq!(s.label(1), Some("2"));
        // Non-numeric labels can't be corrected and are left alone.
        assert_eq!(Slides::from_labels(&labels(&["a", "a", "b"]), true).count(), 2);
    }

    #[test]
    fn notes_shapes() {
        assert!(notes_shape(32.0, 9.0), "16:9 slide + notes right");
        assert!(notes_shape(8.0, 3.0), "4:3 slide + notes right");
        assert!(notes_shape(16.0, 18.0), "16:9 slide + notes below");
        assert!(!notes_shape(16.0, 9.0));
        assert!(!notes_shape(4.0, 3.0));
        assert!(!notes_shape(1.0, 1.0));
        assert!(!notes_shape(0.0, 0.0));
    }

    #[test]
    fn page_ranges_text() {
        assert_eq!(page_ranges(&[]), "");
        assert_eq!(page_ranges(&[4]), "5");
        assert_eq!(page_ranges(&[2, 0, 1, 4, 1]), "1–3 5");
        assert_eq!(page_ranges(&[0, 1, 5, 6, 7, 9]), "1 2 6–8 10");
    }

    #[test]
    fn nearby_pages_order_and_edges() {
        assert_eq!(nearby_pages(5, 32), vec![6, 4, 7, 3]);
        assert_eq!(nearby_pages(0, 32), vec![1, 2]);
        assert_eq!(nearby_pages(1, 32), vec![2, 0, 3]);
        assert_eq!(nearby_pages(31, 32), vec![30, 29]);
        assert_eq!(nearby_pages(0, 1), Vec::<u16>::new());
    }

    #[test]
    fn talk_length_text() {
        assert_eq!(parse_talk_length("20"), Some(1200));
        assert_eq!(parse_talk_length("7:30"), Some(450));
        assert_eq!(parse_talk_length(" 7 : 05 "), Some(425));
        assert_eq!(parse_talk_length("7:30 min"), Some(450));
        assert_eq!(parse_talk_length("0:45"), Some(45));
        assert_eq!(parse_talk_length("1:05:00"), Some(3900));
        assert_eq!(parse_talk_length(""), Some(0));
        assert_eq!(parse_talk_length("0"), Some(0));
        assert_eq!(parse_talk_length("7:60"), None);
        assert_eq!(parse_talk_length("7:"), None);
        assert_eq!(parse_talk_length("abc"), None);
        assert_eq!(parse_talk_length("7.5"), None);
        assert_eq!(parse_talk_length("9999"), Some(MAX_TALK_SECONDS));
        assert_eq!(format_talk_length(0), "no limit");
        assert_eq!(format_talk_length(1200), "20 min");
        assert_eq!(format_talk_length(450), "7:30 min");
        assert_eq!(format_talk_length(425), "7:05 min");
        for s in [45, 450, 1200, 3900] {
            assert_eq!(parse_talk_length(&format_talk_length(s)), Some(s), "round trip {s}");
        }
    }

    #[test]
    fn countdown_text_and_colours() {
        let countdown = |e, l| countdown(e, l, Warnings::default());
        let min = |m: u64| Duration::from_secs(m * 60);
        let twenty = min(20);
        assert_eq!(countdown(Duration::ZERO, twenty), ("20:00".into(), Urgency::Normal));
        assert_eq!(countdown(Duration::from_millis(500), twenty).0, "20:00", "rounded up");
        assert_eq!(countdown(min(2), twenty), ("18:00".into(), Urgency::Normal));
        assert_eq!(countdown(min(15), twenty), ("5:00".into(), Urgency::Soon));
        assert_eq!(countdown(min(19), twenty), ("1:00".into(), Urgency::Last));
        assert_eq!(countdown(twenty, twenty), ("0:00".into(), Urgency::Last));
        assert_eq!(
            countdown(twenty + Duration::from_secs(65), twenty),
            ("+1:05".into(), Urgency::Over)
        );
        // A 4-minute talk: yellow for the last minute (a quarter), red for the last 24 s.
        let four = min(4);
        assert_eq!(countdown(Duration::from_secs(170), four).1, Urgency::Normal);
        assert_eq!(countdown(Duration::from_secs(190), four).1, Urgency::Soon);
        assert_eq!(countdown(Duration::from_secs(220), four).1, Urgency::Last);
    }

    #[test]
    fn countdown_warnings_from_the_settings() {
        let min = |m: u64| Duration::from_secs(m * 60);
        let warn = Warnings { soon: min(10), last: min(2) };
        let at = |elapsed: u64| countdown(min(elapsed), min(60), warn).1;
        assert_eq!(at(49), Urgency::Normal);
        assert_eq!(at(51), Urgency::Soon);
        assert_eq!(at(59), Urgency::Last);
        // Zero: that colour never comes.
        let off = Warnings { soon: Duration::ZERO, last: Duration::ZERO };
        assert_eq!(countdown(min(30), min(30), off).1, Urgency::Normal);
        assert_eq!(countdown(min(31), min(30), off).1, Urgency::Over, "over time stays red");
        let only_red = Warnings { soon: Duration::ZERO, last: min(1) };
        assert_eq!(countdown(min(25), min(30), only_red).1, Urgency::Normal);
        assert_eq!(countdown(min(29) + Duration::from_secs(30), min(30), only_red).1, Urgency::Last);
    }

    fn deck(labels: &[&str]) -> Slides {
        let labels: Vec<Option<String>> = labels.iter().map(|l| Some((*l).to_owned())).collect();
        Slides::from_labels(&labels, false)
    }

    #[test]
    fn same_place_after_the_deck_changed() {
        // Frames 1, 2 (three overlays), 3, 4.
        let old = deck(&["1", "2", "2", "2", "3", "4"]);
        let none = |_| false;
        // Unchanged: every page stays.
        for page in 0..6 {
            assert_eq!(old.same_place(page, &old, none), page);
        }
        // Frame 2 got a fourth overlay: still step 2 of frame 2.
        let more = deck(&["1", "2", "2", "2", "2", "3", "4"]);
        assert_eq!(old.same_place(2, &more, none), 2);
        assert_eq!(old.same_place(4, &more, none), 5, "frame 3 moved down a page");
        // Frame 2 lost overlays: its last page.
        let fewer = deck(&["1", "2", "3", "4"]);
        assert_eq!(old.same_place(3, &fewer, none), 1);
        // A frame inserted before: the labels shift; the title finds frame 3 (now 4).
        let inserted = deck(&["1", "2", "2", "2", "3", "4", "5"]);
        assert_eq!(old.same_place(4, &inserted, none), 4, "label only: the new frame 3");
        assert_eq!(old.same_place(4, &inserted, |s| s == 3), 5, "by title");
        // The search goes outward from the guess: the nearest match wins.
        assert_eq!(old.same_place(4, &inserted, |s| s == 3 || s == 0), 5);
        // A label that's gone: the same slide number (clamped).
        let short = deck(&["1", "2"]);
        assert_eq!(old.same_place(5, &short, none), 1);
        // No labels: page by page, clamped.
        let plain = Slides::per_page(3);
        assert_eq!(Slides::per_page(10).same_place(7, &plain, none), 2);
        assert_eq!(Slides::per_page(10).same_place(1, &plain, none), 1);
    }

    #[test]
    fn navigation_keeps_its_place_on_reload() {
        let mut nav = Navigation::with_slides(deck(&["1", "2", "2", "3"]));
        nav.go_to(2);
        nav.apply(Action::Freeze);
        nav.go_to(3);
        nav.apply(Action::Black);
        let new = nav.reloaded(deck(&["1", "1b", "2", "2", "3"]), |_| false);
        assert_eq!(new.current(), 4, "frame 3");
        assert_eq!(new.frozen_on(), Some(3), "frame 2, step 2");
        assert_eq!(new.cover(), Cover::Black);
        assert_eq!(new.page_count(), 5);
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn timer_waits_for_the_first_page_change() {
        let t0 = Instant::now();
        let mut timer = Timer::default();
        assert_eq!(timer.state(), TimerState::NotStarted);
        assert_eq!(timer.elapsed(t0 + secs(30)), Duration::ZERO);
        timer.page_changed(t0 + secs(30));
        assert_eq!(timer.state(), TimerState::Running);
        assert_eq!(timer.elapsed(t0 + secs(40)), secs(10));
        // Later page changes don't restart it.
        timer.page_changed(t0 + secs(40));
        assert_eq!(timer.elapsed(t0 + secs(50)), secs(20));
    }

    #[test]
    fn timer_pause_and_resume() {
        let t0 = Instant::now();
        let mut timer = Timer::default();
        timer.start(t0);
        timer.toggle(t0 + secs(10));
        assert_eq!(timer.state(), TimerState::Paused);
        assert_eq!(timer.elapsed(t0 + secs(100)), secs(10), "paused time doesn't count");
        timer.toggle(t0 + secs(100));
        assert_eq!(timer.state(), TimerState::Running);
        assert_eq!(timer.elapsed(t0 + secs(105)), secs(15));
        // T while running changes nothing; T while paused resumes.
        timer.start(t0 + secs(105));
        assert_eq!(timer.elapsed(t0 + secs(110)), secs(20));
        timer.toggle(t0 + secs(110));
        timer.start(t0 + secs(200));
        assert_eq!(timer.elapsed(t0 + secs(201)), secs(21));
        // A page change while paused doesn't resume.
        timer.toggle(t0 + secs(201));
        timer.page_changed(t0 + secs(300));
        assert_eq!(timer.state(), TimerState::Paused);
    }

    #[test]
    fn timer_toggle_starts_a_waiting_timer() {
        let t0 = Instant::now();
        let mut timer = Timer::default();
        timer.toggle(t0);
        assert_eq!(timer.state(), TimerState::Running);
    }

    #[test]
    fn timer_reset() {
        let t0 = Instant::now();
        let mut timer = Timer::default();
        timer.start(t0);
        timer.reset();
        assert_eq!(timer.state(), TimerState::NotStarted);
        assert_eq!(timer.elapsed(t0 + secs(50)), Duration::ZERO);
        timer.page_changed(t0 + secs(50));
        assert_eq!(timer.elapsed(t0 + secs(53)), secs(3));
    }

    #[test]
    fn elapsed_format() {
        assert_eq!(format_elapsed(Duration::ZERO), "0:00");
        assert_eq!(format_elapsed(Duration::from_millis(59_999)), "0:59");
        assert_eq!(format_elapsed(secs(245)), "4:05");
        assert_eq!(format_elapsed(secs(3599)), "59:59");
        assert_eq!(format_elapsed(secs(3723)), "1:02:03");
    }

    #[test]
    fn cover_toggling() {
        assert_eq!(Cover::None.toggle(Cover::Black), Cover::Black);
        assert_eq!(Cover::Black.toggle(Cover::Black), Cover::None);
        assert_eq!(Cover::Black.toggle(Cover::White), Cover::White);
        assert_eq!(Cover::White.toggle(Cover::White), Cover::None);
        assert_eq!(Cover::None.label(), None);
        assert_eq!(Cover::White.label(), Some("WHITE"));
    }

    #[test]
    fn starts_on_the_first_page() {
        let nav = Navigation::new(32);
        assert_eq!((nav.current(), nav.page_count(), nav.audience_page()), (0, 32, 0));
        assert_eq!(nav.cover(), Cover::None);
        assert_eq!(nav.frozen_on(), None);
    }

    #[test]
    fn next_and_previous_stop_at_the_ends() {
        let mut nav = Navigation::new(3);
        assert!(!nav.apply(Action::PreviousPage), "nothing before page 1");
        assert!(nav.apply(Action::NextPage));
        assert!(nav.apply(Action::NextPage));
        assert_eq!(nav.current(), 2);
        assert!(!nav.apply(Action::NextPage), "nothing after the last page");
        assert_eq!(nav.current(), 2);
        assert!(nav.apply(Action::PreviousPage));
        assert_eq!(nav.current(), 1);
    }

    #[test]
    fn logical_slides_without_labels_move_one_page() {
        let mut nav = Navigation::new(5);
        assert!(nav.apply(Action::NextSlide));
        assert_eq!(nav.current(), 1);
        assert!(nav.apply(Action::PreviousSlide));
        assert_eq!(nav.current(), 0);
        assert!(!nav.apply(Action::PreviousSlide), "nothing before the first slide");
        assert!(!nav.slides().has_overlays());
    }

    /// The overlay test deck: pages per slide 1, 3, 1, 2, 4, 1.
    fn overlay_deck() -> Navigation {
        Navigation::with_slides(Slides::from_labels(
            &labels(&["1", "2", "2", "2", "3", "4", "4", "5", "5", "5", "5", "6"]),
            false,
        ))
    }

    #[test]
    fn shift_navigation_on_the_overlay_deck() {
        let mut nav = overlay_deck();
        assert_eq!(nav.page_count(), 12);
        // Forward: the first page of each slide.
        let mut visited = vec![nav.current()];
        while nav.apply(Action::NextSlide) {
            visited.push(nav.current());
        }
        assert_eq!(visited, [0, 1, 4, 5, 7, 11]);
        // Backward from the middle of a slide: the previous slide's last page.
        nav.go_to(8); // slide 5, step 2/4
        assert!(nav.apply(Action::PreviousSlide));
        assert_eq!(nav.current(), 6, "slide 4 fully built");
        assert!(nav.apply(Action::PreviousSlide));
        assert_eq!(nav.current(), 4);
        assert!(nav.apply(Action::PreviousSlide));
        assert_eq!(nav.current(), 3, "slide 2 fully built");
        assert!(nav.apply(Action::PreviousSlide));
        assert_eq!(nav.current(), 0);
        assert!(!nav.apply(Action::PreviousSlide));
        // From the middle of the last slide's predecessor there's still a next slide;
        // on the last slide there isn't.
        nav.go_to(11);
        assert!(!nav.apply(Action::NextSlide));
        // Pages still step through every overlay.
        nav.go_to(1);
        assert!(nav.apply(Action::NextPage));
        assert_eq!(nav.current(), 2);
    }

    #[test]
    fn slide_counter_text() {
        let nav = overlay_deck();
        let s = nav.slides();
        assert!(s.has_overlays());
        assert_eq!(s.position(0).text(), "Slide 1/6");
        assert_eq!(s.position(2).text(), "Slide 2/6 (2/3)");
        assert_eq!(s.position(10).text(), "Slide 5/6 (4/4)");
        assert_eq!(s.position(11).text(), "Slide 6/6");
    }

    #[test]
    fn next_preview_modes() {
        let nav = overlay_deck();
        let s = nav.slides();
        assert_eq!(s.next_preview(1, NextPreview::Page), Some(2));
        assert_eq!(s.next_preview(11, NextPreview::Page), None);
        // The next slide fully built, from any page of the current one.
        assert_eq!(s.next_preview(0, NextPreview::Slide), Some(3));
        assert_eq!(s.next_preview(2, NextPreview::Slide), Some(4));
        assert_eq!(s.next_preview(6, NextPreview::Slide), Some(10));
        assert_eq!(s.next_preview(8, NextPreview::Slide), Some(11));
        assert_eq!(s.next_preview(11, NextPreview::Slide), None);
    }

    #[test]
    fn first_last_and_jumps() {
        let mut nav = Navigation::new(32);
        assert!(nav.apply(Action::LastPage));
        assert_eq!(nav.current(), 31);
        assert!(!nav.apply(Action::LastPage));
        assert!(nav.apply(Action::FirstPage));
        assert_eq!(nav.current(), 0);
        assert!(!nav.apply(Action::FirstPage));
        assert!(nav.apply(Action::GoTo(11)));
        assert_eq!(nav.current(), 11);
        assert!(!nav.apply(Action::GoTo(11)), "same page is no change");
        // Out of range: clamped to the last page.
        assert!(nav.apply(Action::GoTo(500)));
        assert_eq!(nav.current(), 31);
    }

    #[test]
    fn go_to_clamps_both_ways() {
        let mut nav = Navigation::new(10);
        assert!(!nav.go_to(-5));
        assert_eq!(nav.current(), 0);
        assert!(nav.go_to(i64::MAX));
        assert_eq!(nav.current(), 9);
    }

    #[test]
    fn a_deck_without_pages_counts_as_one() {
        let mut nav = Navigation::new(0);
        assert_eq!(nav.page_count(), 1);
        assert!(!nav.apply(Action::NextPage));
        assert!(!nav.apply(Action::LastPage));
        assert_eq!(nav.current(), 0);
    }

    #[test]
    fn black_and_white_screen() {
        let mut nav = Navigation::new(5);
        assert!(nav.apply(Action::Black));
        assert_eq!(nav.cover(), Cover::Black);
        assert!(nav.apply(Action::White), "the other key switches colour");
        assert_eq!(nav.cover(), Cover::White);
        assert!(nav.apply(Action::White));
        assert_eq!(nav.cover(), Cover::None);
        // Navigating while black keeps it black.
        nav.apply(Action::Black);
        nav.apply(Action::NextPage);
        assert_eq!((nav.cover(), nav.current()), (Cover::Black, 1));
    }

    #[test]
    fn freeze_keeps_the_audience_page() {
        let mut nav = Navigation::new(10);
        nav.apply(Action::GoTo(3));
        assert!(nav.apply(Action::Freeze));
        assert_eq!(nav.frozen_on(), Some(3));
        nav.apply(Action::NextPage);
        nav.apply(Action::NextPage);
        assert_eq!((nav.current(), nav.audience_page()), (5, 3));
        // Unfreezing shows the presenter's page.
        assert!(nav.apply(Action::Freeze));
        assert_eq!((nav.frozen_on(), nav.audience_page()), (None, 5));
    }

    #[test]
    fn reset_view_clears_cover_and_freeze_but_keeps_the_page() {
        let mut nav = Navigation::new(10);
        nav.apply(Action::GoTo(4));
        nav.apply(Action::Freeze);
        nav.apply(Action::White);
        nav.reset_view();
        assert_eq!(nav.cover(), Cover::None);
        assert_eq!(nav.frozen_on(), None);
        assert_eq!(nav.current(), 4);
    }

    #[test]
    fn other_actions_are_not_navigation() {
        let mut nav = Navigation::new(10);
        let before = nav.clone();
        for action in [
            Action::SwapScreens,
            Action::NextMonitor,
            Action::TimerStart,
            Action::OpenFile,
            Action::ClosePresentation,
            Action::Quit,
            Action::Start,
        ] {
            assert!(!nav.apply(action), "{action:?}");
        }
        assert_eq!(nav, before);
    }
}
