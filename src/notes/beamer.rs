//! Beamer split-page notes (plan.md §5): with `\setbeameroption{show notes on second
//! screen=right}` every PDF page holds the slide and its notes side by side (or stacked
//! with `=bottom` / `=top`, or mirrored with `=left`). The audience sees only the slide
//! half; the notes half goes to the presenter (step 35).
//!
//! The page is rendered once at the size that makes the wanted half fit its window, and
//! the half is cut out when the image goes to the GPU ([`Part::crop`]).

use crate::gpu::slide_pass::PixelRect;

/// Where the notes are on a split page. Only `Right` is detected; the others are chosen
/// in the start screen's notes dropdown ([`NotesLayout`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotesSide {
    Right,
    Left,
    Bottom,
    Top,
}

impl NotesSide {
    /// The half with the slide.
    pub fn slide_part(self) -> Part {
        match self {
            NotesSide::Right => Part::Left,
            NotesSide::Left => Part::Right,
            NotesSide::Bottom => Part::Top,
            NotesSide::Top => Part::Bottom,
        }
    }

    /// The half with the notes.
    pub fn notes_part(self) -> Part {
        match self {
            NotesSide::Right => Part::Right,
            NotesSide::Left => Part::Left,
            NotesSide::Bottom => Part::Bottom,
            NotesSide::Top => Part::Top,
        }
    }
}

/// The notes choice for a PDF (start screen dropdown, saved per PDF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotesLayout {
    /// Use what [`detect`] finds.
    #[default]
    Auto,
    /// The whole page is the slide.
    None,
    Right,
    Left,
    Bottom,
    Top,
}

impl NotesLayout {
    /// Every choice, in dropdown order.
    pub const ALL: [NotesLayout; 6] = [
        NotesLayout::Auto,
        NotesLayout::None,
        NotesLayout::Right,
        NotesLayout::Left,
        NotesLayout::Bottom,
        NotesLayout::Top,
    ];

    /// Where the notes are, given what detection found.
    pub fn resolve(self, detected: Option<NotesSide>) -> Option<NotesSide> {
        match self {
            NotesLayout::Auto => detected,
            NotesLayout::None => None,
            NotesLayout::Right => Some(NotesSide::Right),
            NotesLayout::Left => Some(NotesSide::Left),
            NotesLayout::Bottom => Some(NotesSide::Bottom),
            NotesLayout::Top => Some(NotesSide::Top),
        }
    }

    /// Text for the dropdown.
    pub fn label(self, detected: Option<NotesSide>) -> String {
        match self {
            NotesLayout::Auto => match detected {
                Some(side) => format!("Automatic (notes {})", side.name()),
                None => "Automatic (no notes found)".to_owned(),
            },
            NotesLayout::None => "No notes (the whole page is the slide)".to_owned(),
            other => format!("Notes {}", other.resolve(None).map_or("", NotesSide::name)),
        }
    }
}

impl NotesSide {
    /// "on the right", "below", …
    pub fn name(self) -> &'static str {
        match self {
            NotesSide::Right => "on the right",
            NotesSide::Left => "on the left",
            NotesSide::Bottom => "below",
            NotesSide::Top => "on top",
        }
    }
}

/// Guesses split notes from the page shape: two slides side by side make a page twice as
/// wide as a slide (16:9 → 32:9, 4:3 → 8:3), each half shaped like a slide (between 6:5 and
/// 2:1). Such pages get notes on the right, Beamer's usual choice. Stacked pages
/// (`=bottom`) look too much like portrait documents to be guessed; they and `=left` /
/// `=top` are chosen by hand (step 35).
pub fn detect(page_w: f32, page_h: f32) -> Option<NotesSide> {
    if page_w <= 0.0 || page_h <= 0.0 {
        return None;
    }
    let half = (page_w / 2.0) / page_h;
    (page_w / page_h >= 2.4 && (1.2..=2.0).contains(&half)).then_some(NotesSide::Right)
}

/// Which part of a page is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Part {
    #[default]
    Whole,
    Left,
    Right,
    Top,
    Bottom,
}

impl Part {
    /// How many parts the page is cut into across and down.
    fn divisions(self) -> (u32, u32) {
        match self {
            Part::Whole => (1, 1),
            Part::Left | Part::Right => (2, 1),
            Part::Top | Part::Bottom => (1, 2),
        }
    }

    /// The size of this part of a `page_w × page_h` page (PDF points).
    pub fn size_of(self, page_w: f32, page_h: f32) -> (f32, f32) {
        let (across, down) = self.divisions();
        (page_w / across as f32, page_h / down as f32)
    }

    /// The size to render the whole page at so that this part comes out `w × h` pixels.
    pub fn page_pixels(self, w: u32, h: u32) -> (u32, u32) {
        let (across, down) = self.divisions();
        (w * across, h * down)
    }

    /// This part of the page as fractions `(left, top, right, bottom)`, measured from the
    /// top left corner (0 to 1). Used to read the slide's text without the notes half.
    pub fn fraction(self) -> (f32, f32, f32, f32) {
        match self {
            Part::Whole => (0.0, 0.0, 1.0, 1.0),
            Part::Left => (0.0, 0.0, 0.5, 1.0),
            Part::Right => (0.5, 0.0, 1.0, 1.0),
            Part::Top => (0.0, 0.0, 1.0, 0.5),
            Part::Bottom => (0.0, 0.5, 1.0, 1.0),
        }
    }

    /// This part of an image of `page_w × page_h` pixels. For a page rendered at
    /// [`Part::page_pixels`] it is exactly the asked size; for other sizes (placeholders)
    /// an odd pixel goes to the right / bottom half.
    pub fn crop(self, page_w: u32, page_h: u32) -> PixelRect {
        let (half_w, half_h) = (page_w / 2, page_h / 2);
        let (x, y, width, height) = match self {
            Part::Whole => (0, 0, page_w, page_h),
            Part::Left => (0, 0, half_w, page_h),
            Part::Right => (half_w, 0, page_w - half_w, page_h),
            Part::Top => (0, 0, page_w, half_h),
            Part::Bottom => (0, half_h, page_w, page_h - half_h),
        };
        PixelRect { x, y, width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_side_by_side_notes() {
        assert_eq!(detect(32.0, 9.0), Some(NotesSide::Right), "16:9 slides");
        assert_eq!(detect(8.0, 3.0), Some(NotesSide::Right), "4:3 slides");
        assert_eq!(detect(32.0, 10.0), Some(NotesSide::Right), "16:10 slides");
        // The notes test deck's page size in points.
        assert_eq!(detect(728.5, 204.9), Some(NotesSide::Right));
        assert_eq!(detect(16.0, 9.0), None);
        assert_eq!(detect(4.0, 3.0), None);
        assert_eq!(detect(595.0, 842.0), None, "A4 portrait");
        assert_eq!(detect(16.0, 18.0), None, "stacked: chosen by hand");
        assert_eq!(detect(10.0, 1.0), None, "a banner, not two slides");
        assert_eq!(detect(0.0, 0.0), None);
    }

    #[test]
    fn part_fractions() {
        assert_eq!(Part::Whole.fraction(), (0.0, 0.0, 1.0, 1.0));
        assert_eq!(Part::Left.fraction(), (0.0, 0.0, 0.5, 1.0));
        assert_eq!(Part::Bottom.fraction(), (0.0, 0.5, 1.0, 1.0));
    }

    #[test]
    fn slide_and_notes_halves() {
        for side in [NotesSide::Right, NotesSide::Left, NotesSide::Bottom, NotesSide::Top] {
            assert_ne!(side.slide_part(), side.notes_part());
        }
        assert_eq!(NotesSide::Right.slide_part(), Part::Left);
        assert_eq!(NotesSide::Left.slide_part(), Part::Right);
        assert_eq!(NotesSide::Bottom.slide_part(), Part::Top);
        assert_eq!(NotesSide::Top.slide_part(), Part::Bottom);
    }

    #[test]
    fn notes_choices() {
        let right = Some(NotesSide::Right);
        assert_eq!(NotesLayout::Auto.resolve(right), right);
        assert_eq!(NotesLayout::Auto.resolve(None), None);
        assert_eq!(NotesLayout::None.resolve(right), None);
        assert_eq!(NotesLayout::Bottom.resolve(right), Some(NotesSide::Bottom));
        assert_eq!(NotesLayout::Top.resolve(None), Some(NotesSide::Top));
        assert_eq!(NotesLayout::Left.resolve(None), Some(NotesSide::Left));
        assert_eq!(NotesLayout::Auto.label(right), "Automatic (notes on the right)");
        assert_eq!(NotesLayout::Auto.label(None), "Automatic (no notes found)");
        assert_eq!(NotesLayout::Bottom.label(right), "Notes below");
        assert_eq!(NotesLayout::ALL.len(), 6);
    }

    #[test]
    fn part_sizes() {
        assert_eq!(Part::Left.size_of(32.0, 9.0), (16.0, 9.0));
        assert_eq!(Part::Bottom.size_of(16.0, 18.0), (16.0, 9.0));
        assert_eq!(Part::Whole.size_of(16.0, 9.0), (16.0, 9.0));
        assert_eq!(Part::Right.page_pixels(1920, 1080), (3840, 1080));
        assert_eq!(Part::Top.page_pixels(1920, 1080), (1920, 2160));
        assert_eq!(Part::Whole.page_pixels(800, 450), (800, 450));
    }

    #[test]
    fn crops() {
        let rect = |x, y, width, height| PixelRect { x, y, width, height };
        // Rendered for the part: exactly the asked size.
        assert_eq!(Part::Left.crop(3840, 1080), rect(0, 0, 1920, 1080));
        assert_eq!(Part::Right.crop(3840, 1080), rect(1920, 0, 1920, 1080));
        assert_eq!(Part::Top.crop(1920, 2160), rect(0, 0, 1920, 1080));
        assert_eq!(Part::Bottom.crop(1920, 2160), rect(0, 1080, 1920, 1080));
        assert_eq!(Part::Whole.crop(5, 7), rect(0, 0, 5, 7));
        // Odd sizes: the halves together cover the page.
        assert_eq!(Part::Left.crop(101, 50), rect(0, 0, 50, 50));
        assert_eq!(Part::Right.crop(101, 50), rect(50, 0, 51, 50));
        assert_eq!(Part::Bottom.crop(10, 9), rect(0, 4, 10, 5));
    }
}
