//! Page rendering: the PDFium render thread (`pdfium`) and the LRU cache (`cache`) used for
//! rendered pages and textures (plan.md §3).

pub mod cache;
pub mod pdfium;

/// A rendered page in BGRA byte order (what PDFium produces), `width * 4` bytes per row.
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}
