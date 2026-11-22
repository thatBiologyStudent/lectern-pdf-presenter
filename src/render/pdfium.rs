//! PDFium loading, document opening and page rendering, and the render thread that
//! does all of it (plan.md §3): the main thread never calls PDFium, so a slow page can't
//! freeze the windows.
//!
//! The main thread sends commands through a channel; finished pages and errors come
//! back through a callback (the app's callback wakes its event loop). Opening a document
//! waits for the answer, which is quick; rendering doesn't.
//!
//! Rendering works from a **wish list**: the main thread sends every page it wants, most
//! important first ([`Renderer::want`]). A new list replaces the old one, so pages that are
//! no longer needed (the presenter moved on) are never rendered. Between two pages the
//! thread picks up new commands.
//!
//! Documents are read into memory when opened, so the file isn't kept open: LaTeX can
//! rewrite it during a talk, and a half-written file never reaches a page being rendered
//! (hot reload, step 46).
//!
//! Replies are numbered. A wish list says which reply the main thread had seen when it
//! made the list; pages whose replies were sent after that are on their way and are not
//! rendered again.

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, TryRecvError, bounded, unbounded};

use pdfium_render::prelude::*;

use super::RenderedPage;

/// PDFium can only be bound once per process, so there is one shared instance.
static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// The shared PDFium instance, loaded on first use.
pub fn instance() -> Result<&'static Pdfium, String> {
    PDFIUM
        .get_or_init(|| load().map_err(|err| err.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

/// Errors when loading the PDFium library.
#[derive(Debug)]
pub struct LoadError {
    /// Every location that was tried, with the reason it failed.
    pub attempts: Vec<(PathBuf, String)>,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = Pdfium::pdfium_platform_library_name();
        let name = name.to_string_lossy();
        writeln!(
            f,
            "Lectern reads PDFs with the PDFium library ({name}), and it wasn't found or \
             couldn't be loaded.\n\n\
             Put {name} next to the program (it comes with the release download). For a build \
             from source, scripts/fetch-pdfium downloads it. The variable {PDFIUM_DIR_VAR} can name \
             another folder.\n\nPlaces tried:"
        )?;
        for (path, reason) in &self.attempts {
            writeln!(f, "  {}: {reason}", path.display())?;
        }
        Ok(())
    }
}

/// Environment variable naming the folder PDFium is loaded from, instead of the usual
/// places (portable setups; tests of the "PDFium missing" message).
pub const PDFIUM_DIR_VAR: &str = "LECTERN_PDFIUM";

/// Directories searched for the PDFium library, in order.
fn candidate_dirs() -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os(PDFIUM_DIR_VAR) {
        return vec![PathBuf::from(dir)];
    }
    let mut dirs = Vec::new();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        // macOS app bundle: Contents/MacOS/<exe> → Contents/Frameworks/
        if cfg!(target_os = "macos") {
            dirs.push(exe_dir.join("../Frameworks"));
        }
        dirs.push(exe_dir.clone());
        // `cargo test` binaries live in target/<profile>/deps/
        if let Some(parent) = exe_dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    // Development fallback: the vendored copy from scripts/fetch-pdfium.*
    if let Some(vendor) = option_env!("PDFIUM_VENDOR_DIR") {
        dirs.push(PathBuf::from(vendor));
    }
    dirs
}

/// Loads PDFium from next to the executable, the vendor directory, or the system.
/// Use [`instance`] instead: this can only succeed once per process.
fn load() -> Result<Pdfium, LoadError> {
    let mut attempts = Vec::new();
    for dir in candidate_dirs() {
        let path = Pdfium::pdfium_platform_library_name_at_path(&dir);
        if !path.exists() {
            attempts.push((path, "not found".to_owned()));
            continue;
        }
        match Pdfium::bind_to_library(&path) {
            Ok(bindings) => {
                log::info!("Loaded PDFium from {}", path.display());
                return Ok(Pdfium::new(bindings));
            }
            Err(err) => attempts.push((path, err.to_string())),
        }
    }
    if std::env::var_os(PDFIUM_DIR_VAR).is_some() {
        return Err(LoadError { attempts });
    }
    match Pdfium::bind_to_system_library() {
        Ok(bindings) => {
            log::info!("Loaded PDFium from the system library path");
            Ok(Pdfium::new(bindings))
        }
        Err(err) => {
            attempts.push((
                PathBuf::from(Pdfium::pdfium_platform_library_name()),
                format!("system library: {err}"),
            ));
            Err(LoadError { attempts })
        }
    }
}

/// Why a document could not be opened.
#[derive(Debug)]
pub enum OpenError {
    /// The PDF needs a password (none or a wrong one was given).
    PasswordRequired,
    /// Any other problem: missing file, broken PDF, …
    Other(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::PasswordRequired => write!(f, "this PDF needs a password"),
            OpenError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// Opens a PDF. With `password: None`, PDFium uses an empty password, which is enough
/// for PDFs that are encrypted only to restrict permissions (printing, copying, …).
#[cfg(test)]
pub fn open<'a>(
    pdfium: &'a Pdfium,
    path: &Path,
    password: Option<&str>,
) -> Result<PdfDocument<'a>, OpenError> {
    open_bytes(pdfium, path, read_file(path)?, password)
}

/// Reads a PDF file into memory (the error names the file).
pub fn read_file(path: &Path) -> Result<Vec<u8>, OpenError> {
    std::fs::read(path).map_err(|io| OpenError::Other(format!("{}: {io}", path.display())))
}

/// Opens a PDF already read into memory; `path` only names it in errors.
pub fn open_bytes<'a>(
    pdfium: &'a Pdfium,
    path: &Path,
    bytes: Vec<u8>,
    password: Option<&str>,
) -> Result<PdfDocument<'a>, OpenError> {
    pdfium
        .load_pdf_from_byte_vec(bytes, password)
        .map_err(|err| match err {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                OpenError::PasswordRequired
            }
            PdfiumError::IoError(io) => OpenError::Other(format!("{}: {io}", path.display())),
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
                OpenError::Other(format!("{}: not a valid PDF file", path.display()))
            }
            other => OpenError::Other(format!("{}: {other:?}", path.display())),
        })
}

/// A page to render: which document (see [`DocInfo::id`]), which page, and the exact size
/// in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderRequest {
    pub doc: u64,
    pub page: u16,
    pub width: u32,
    pub height: u32,
}

/// What the render thread sends back.
pub enum RenderReply {
    Rendered {
        /// Numbers the replies: 1, 2, 3, … (see [`Renderer::want`]).
        seq: u64,
        request: RenderRequest,
        page: RenderedPage,
        /// Time PDFium took.
        took: Duration,
    },
    Failed {
        seq: u64,
        request: RenderRequest,
        error: String,
    },
}

impl RenderReply {
    /// The reply's number.
    pub fn seq(&self) -> u64 {
        match self {
            RenderReply::Rendered { seq, .. } | RenderReply::Failed { seq, .. } => *seq,
        }
    }
}

impl fmt::Debug for RenderReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderReply::Rendered { seq, request, took, .. } => {
                write!(f, "Rendered #{seq} ({request:?} in {took:?})")
            }
            RenderReply::Failed { seq, request, error } => {
                write!(f, "Failed #{seq} ({request:?}: {error})")
            }
        }
    }
}

/// An open document, as the main thread knows it.
#[derive(Debug, Clone)]
pub struct DocInfo {
    /// Unique per opening: requests for a document that was closed or replaced are skipped.
    pub id: u64,
    /// Size of each page in PDF points (`(0, 0)` if PDFium couldn't tell).
    pub page_sizes: Vec<(f32, f32)>,
    /// Each page's label (`/PageLabels`), if it has one. Beamer: the frame number.
    pub labels: Vec<Option<String>>,
}

enum Command {
    Open {
        path: PathBuf,
        bytes: Vec<u8>,
        password: Option<String>,
        reply: Sender<Result<DocInfo, OpenError>>,
    },
    Close,
    /// Replaces the wish list (most important first). `seen`: the number of the last
    /// reply the main thread had handled when it made the list.
    Want { list: Vec<RenderRequest>, seen: u64 },
    /// Loads PDFium if it isn't yet; answers whether that worked.
    Check { reply: Sender<Result<(), String>> },
    /// The title of a page (see [`Renderer::title`]).
    Title {
        doc: u64,
        page: u16,
        part: (f32, f32, f32, f32),
        reply: Sender<Option<String>>,
    },
}

/// The render thread. Dropping it ends the thread (after the page it is working on).
pub struct Renderer {
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
}

impl Renderer {
    /// Starts the thread. `on_reply` is called on the render thread for every finished
    /// or failed page.
    pub fn start(on_reply: impl Fn(RenderReply) + Send + 'static) -> Self {
        let (commands, receiver) = unbounded::<Command>();
        let thread = std::thread::Builder::new()
            .name("pdfium".into())
            .spawn(move || {
                // The open document lives on this thread only.
                let mut current: Option<(u64, PdfDocument<'static>)> = None;
                let mut next_id = 1;
                let mut queue: VecDeque<RenderRequest> = VecDeque::new();
                // Replies sent and not yet seen by the main thread (number, request).
                let mut unseen: VecDeque<(u64, RenderRequest)> = VecDeque::new();
                let mut seq = 0;
                loop {
                    // Take every waiting command before rendering the next page; wait for
                    // one only when there is nothing to render.
                    let command = if queue.is_empty() {
                        match receiver.recv() {
                            Ok(command) => command,
                            Err(_) => break,
                        }
                    } else {
                        match receiver.try_recv() {
                            Ok(command) => command,
                            Err(TryRecvError::Empty) => {
                                let request = queue.pop_front().expect("not empty");
                                // A request for a closed or replaced document is skipped.
                                if let Some((_, document)) =
                                    current.as_ref().filter(|(id, _)| *id == request.doc)
                                {
                                    seq += 1;
                                    unseen.push_back((seq, request));
                                    on_reply(render(document, request, seq));
                                }
                                continue;
                            }
                            Err(TryRecvError::Disconnected) => break,
                        }
                    };
                    match command {
                        Command::Open {
                            path,
                            bytes,
                            password,
                            reply,
                        } => {
                            // The old document stays open if the new one fails (wrong
                            // password, broken file): the app keeps showing it.
                            let answer = open_checked(&path, bytes, password.as_deref()).map(|document| {
                                let id = next_id;
                                next_id += 1;
                                let page_sizes = (0..page_count(&document))
                                    .map(|i| page_size(&document, i).unwrap_or((0.0, 0.0)))
                                    .collect();
                                let labels = page_labels(&document);
                                current = Some((id, document));
                                queue.clear();
                                DocInfo {
                                    id,
                                    page_sizes,
                                    labels,
                                }
                            });
                            let _ = reply.send(answer);
                        }
                        Command::Close => {
                            current = None;
                            queue.clear();
                        }
                        Command::Check { reply } => {
                            let _ = reply.send(instance().map(|_| ()));
                        }
                        Command::Want { list, seen } => {
                            unseen.retain(|&(n, _)| n > seen);
                            queue = list
                                .into_iter()
                                .filter(|r| !unseen.iter().any(|(_, u)| u == r))
                                .collect();
                        }
                        Command::Title {
                            doc,
                            page,
                            part,
                            reply,
                        } => {
                            let title = current
                                .as_ref()
                                .filter(|(id, _)| *id == doc)
                                .and_then(|(_, document)| page_title(document, page, part));
                            let _ = reply.send(title);
                        }
                    }
                }
            })
            .expect("could not start the render thread");
        Self {
            commands: Some(commands),
            thread: Some(thread),
        }
    }

    /// Opens a PDF on the render thread and waits for the answer. On success it replaces
    /// the open document; on failure the open one stays.
    #[cfg(test)]
    pub fn open(&self, path: &Path, password: Option<&str>) -> Result<DocInfo, OpenError> {
        self.open_bytes(path, read_file(path)?, password)
    }

    /// Like [`Renderer::open`], with the file already read (`path` names it in errors).
    pub fn open_bytes(&self, path: &Path, bytes: Vec<u8>, password: Option<&str>) -> Result<DocInfo, OpenError> {
        let (reply, answer) = bounded(1);
        self.send(Command::Open {
            path: path.to_owned(),
            bytes,
            password: password.map(str::to_owned),
            reply,
        });
        answer
            .recv()
            .unwrap_or_else(|_| Err(OpenError::Other("the render thread stopped".to_owned())))
    }

    /// Loads PDFium on the render thread (if it isn't yet) and says whether it is there.
    /// The error explains what to do.
    pub fn check(&self) -> Result<(), String> {
        let (reply, answer) = bounded(1);
        self.send(Command::Check { reply });
        answer.recv().unwrap_or_else(|_| Err("the render thread stopped".to_owned()))
    }

    /// Closes the open document (frees its memory).
    pub fn close(&self) {
        self.send(Command::Close);
    }

    /// Replaces the wish list: these pages, most important first. Each one comes back
    /// through the callback; pages of the old list that aren't in the new one are dropped.
    ///
    /// `seen` is the number of the last reply the caller has handled ([`RenderReply::seq`]):
    /// pages replied to after that are on their way and are not rendered again.
    pub fn want(&self, list: Vec<RenderRequest>, seen: u64) {
        self.send(Command::Want { list, seen });
    }

    /// The title of page `page` of document `doc`, read from its text: the biggest text
    /// near the top of the page part `part` (fractions `(left, top, right, bottom)`, see
    /// [`page_title`]). Waits for the answer (a few milliseconds, or one page render if
    /// the thread is busy). `None` without text or for a closed document.
    pub fn title(&self, doc: u64, page: u16, part: (f32, f32, f32, f32)) -> Option<String> {
        let (reply, answer) = bounded(1);
        self.send(Command::Title {
            doc,
            page,
            part,
            reply,
        });
        answer.recv().ok().flatten()
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands
            && commands.send(command).is_err()
        {
            log::error!("The render thread stopped");
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // Closing the channel ends the thread's loop.
        self.commands = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("The render thread panicked");
        }
    }
}

/// Renders one request (on the render thread).
fn render(document: &PdfDocument<'_>, request: RenderRequest, seq: u64) -> RenderReply {
    let started = Instant::now();
    match render_page(document, request.page, request.width, request.height) {
        Ok(page) => RenderReply::Rendered {
            seq,
            request,
            page,
            took: started.elapsed(),
        },
        Err(error) => RenderReply::Failed { seq, request, error },
    }
}

/// Whether `bytes` look like a whole PDF: `%%EOF` near the end. LaTeX writes the file
/// from the start and adds that last; a half-written file would otherwise be repaired by
/// PDFium into a shorter deck.
pub fn looks_complete(bytes: &[u8]) -> bool {
    let tail = &bytes[bytes.len().saturating_sub(1024)..];
    tail.windows(5).any(|w| w == b"%%EOF")
}

/// Loads PDFium if needed and opens `path`; a PDF without pages is an error.
fn open_checked(path: &Path, bytes: Vec<u8>, password: Option<&str>) -> Result<PdfDocument<'static>, OpenError> {
    let pdfium = instance().map_err(OpenError::Other)?;
    let document = open_bytes(pdfium, path, bytes, password)?;
    if page_count(&document) == 0 {
        return Err(OpenError::Other(format!("{} has no pages", path.display())));
    }
    Ok(document)
}

/// Number of pages (pdfium-render uses `i32` indices; the app uses `u16`).
pub fn page_count(document: &PdfDocument<'_>) -> u16 {
    u16::try_from(document.pages().len().max(0)).unwrap_or(u16::MAX)
}

/// Size of a page in PDF points (1/72 inch).
pub fn page_labels(document: &PdfDocument<'_>) -> Vec<Option<String>> {
    document
        .pages()
        .iter()
        .take(usize::from(page_count(document)))
        .map(|page| page.label().map(str::to_owned))
        .collect()
}

pub fn page_size(document: &PdfDocument<'_>, index: u16) -> Option<(f32, f32)> {
    let rect = document.pages().page_size(PdfPageIndex::from(index)).ok()?;
    Some((rect.width().value, rect.height().value))
}

/// One character for [`title_from_chars`]: position as fractions of the page part from
/// its top left corner, font size in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextChar {
    pub ch: char,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

/// The upper part of a slide where its title is looked for (Beamer frame titles sit at
/// the top, below an optional headline).
const TITLE_AREA: f32 = 0.4;
/// Titles are cut to this many characters.
const TITLE_MAX: usize = 80;

/// The slide title from its characters (in content order): the characters in the biggest
/// font size in the top [`TITLE_AREA`] of the part, joined into one line. Falls back to
/// the first line of text when nothing is up there. Empty when there's no text.
pub fn title_from_chars(chars: &[TextChar]) -> String {
    let visible = |c: &TextChar| !c.ch.is_whitespace() && !c.ch.is_control();
    let top: Vec<&TextChar> = chars.iter().filter(|c| c.y <= TITLE_AREA).collect();
    let biggest = top.iter().filter(|c| visible(c)).map(|c| c.size).fold(0.0_f32, f32::max);
    let mut title = String::new();
    if biggest > 0.0 {
        // The title's characters, plus the spaces between them (PDFium generates spaces
        // and line breaks between words and lines; they have no useful size).
        let mut gap = false;
        for c in &top {
            if !visible(c) {
                gap = true;
            } else if (c.size - biggest).abs() <= biggest * 0.1 {
                if gap && !title.is_empty() {
                    title.push(' ');
                }
                title.push(c.ch);
                gap = false;
            } else if !title.is_empty() {
                gap = true; // other text in between: a word break at most
            }
        }
    } else {
        // No text up there: the first line of the text.
        for c in chars {
            if c.ch == '\n' || c.ch == '\r' {
                if title.trim().is_empty() {
                    title.clear();
                    continue;
                }
                break;
            }
            title.push(if c.ch.is_whitespace() || c.ch.is_control() { ' ' } else { c.ch });
        }
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    match title.char_indices().nth(TITLE_MAX) {
        Some((cut, _)) => format!("{}…", title[..cut].trim_end()),
        None => title,
    }
}

/// The title of page `index` (see [`title_from_chars`]), reading only the part `part`
/// (fractions `(left, top, right, bottom)` from the top left; Beamer notes pages: the
/// slide half). `None` if the page has no text there.
pub fn page_title(document: &PdfDocument<'_>, index: u16, part: (f32, f32, f32, f32)) -> Option<String> {
    let page = document.pages().get(PdfPageIndex::from(index)).ok()?;
    let (w, h) = (page.width().value, page.height().value);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (left, top, right, bottom) = part;
    let (part_w, part_h) = ((right - left) * w, (bottom - top) * h);
    let text = page.text().ok()?;
    let mut chars: Vec<TextChar> = Vec::new();
    for c in text.chars().iter() {
        let Some(ch) = c.unicode_char() else {
            continue;
        };
        // Generated spaces and line breaks have no useful position; they take the last one.
        let (x, y) = match c.loose_bounds() {
            Ok(b) if !ch.is_whitespace() && !ch.is_control() => {
                let cx = (b.left().value + b.right().value) / 2.0;
                let cy = (b.top().value + b.bottom().value) / 2.0;
                ((cx - left * w) / part_w, (h - cy - top * h) / part_h)
            }
            _ => match chars.last() {
                Some(&TextChar { x, y, .. }) => (x, y),
                None => continue,
            },
        };
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
            continue;
        }
        chars.push(TextChar {
            ch,
            x,
            y,
            size: c.scaled_font_size().value,
        });
    }
    let title = title_from_chars(&chars);
    (!title.is_empty()).then_some(title)
}

/// Renders page `index` to exactly `width × height` pixels in BGRA byte order.
pub fn render_page(
    document: &PdfDocument<'_>,
    index: u16,
    width: u32,
    height: u32,
) -> Result<RenderedPage, String> {
    let page = document
        .pages()
        .get(PdfPageIndex::from(index))
        .map_err(|err| format!("page {}: {err:?}", index + 1))?;
    let config = PdfRenderConfig::new()
        .set_target_size(width as Pixels, height as Pixels)
        .set_format(PdfBitmapFormat::BGRA)
        // pdfium-render turns this flag on by default, which makes PDFium output RGBA.
        // We want PDFium's native BGRA, which matches the BGRA texture (no conversion).
        .set_reverse_byte_order(false)
        .render_annotations(true)
        .render_form_data(true);
    let bitmap = page
        .render_with_config(&config)
        .map_err(|err| format!("rendering page {}: {err:?}", index + 1))?;

    let (w, h) = (bitmap.width() as u32, bitmap.height() as u32);
    let raw = bitmap.as_raw_bytes();
    Ok(RenderedPage {
        width: w,
        height: h,
        bgra: remove_row_padding(raw, w, h),
    })
}

/// PDFium may pad each bitmap row; the GPU upload expects exactly `width * 4` bytes per row.
fn remove_row_padding(raw: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    let row = width as usize * 4;
    if height == 0 || raw.len() == row * height as usize {
        return raw;
    }
    let stride = raw.len() / height as usize;
    raw.chunks(stride)
        .take(height as usize)
        .flat_map(|chunk| &chunk[..row])
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {

    /// PDFium's `FPDF_GetLastError` is process-global; serialize tests that call PDFium
    /// (the real app only ever calls PDFium from the single render thread).
    fn pdfium_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn test_data(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
    }

    #[test]
    fn locked_pdf_needs_the_right_password() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium should load");
        let path = test_data("locked.pdf");
        assert!(matches!(
            open(pdfium, &path, None),
            Err(OpenError::PasswordRequired)
        ));
        assert!(matches!(
            open(pdfium, &path, Some("wrong")),
            Err(OpenError::PasswordRequired)
        ));
        let doc = open(pdfium, &path, Some("secret")).expect("right password opens it");
        assert_eq!(page_count(&doc), 2);
    }

    /// The generated decks in `tests/decks/` (step 31): page count, page shape, and the page
    /// labels Beamer writes (the frame number on every page of a frame).
    #[test]
    fn test_decks_open() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium should load");
        let decks: [(&str, u16, f32, &[&str]); 4] = [
            ("overlays.pdf", 12, 16.0 / 9.0, &["1", "2", "2", "2", "3", "4", "4", "5", "5", "5", "5", "6"]),
            // With pgfpages (notes on the second screen) the labels lag one page behind the
            // frames (frames 1 2 3 3 4); step 32 has to cope with that.
            ("notes-right.pdf", 5, 32.0 / 9.0, &["1", "1", "2", "2", "3"]),
            ("aspect-4x3.pdf", 3, 4.0 / 3.0, &["1", "2", "3"]),
            ("aspect-16x9.pdf", 3, 16.0 / 9.0, &["1", "2", "3"]),
        ];
        for (name, pages, ratio, labels) in decks {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/decks").join(name);
            let doc = open(pdfium, &path, None).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(page_count(&doc), pages, "{name}");
            let (w, h) = page_size(&doc, 0).expect("size");
            assert!((w / h - ratio).abs() < 0.01, "{name}: {w}x{h}");
            let got: Vec<String> = page_labels(&doc)
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect();
            assert_eq!(got, labels, "{name}: page labels");
        }
    }

    /// Characters of `text` on one line at height `y` in font size `size`.
    fn line(text: &str, y: f32, size: f32) -> Vec<TextChar> {
        text.chars()
            .enumerate()
            .map(|(i, ch)| TextChar {
                ch,
                x: 0.05 + i as f32 * 0.01,
                y,
                size,
            })
            .collect()
    }

    #[test]
    fn title_is_the_biggest_text_at_the_top() {
        let mut chars = line("Section 2", 0.03, 7.0); // headline
        chars.extend(line("\r\n", 0.03, 0.0));
        chars.extend(line("Bone homeostasis", 0.12, 14.0));
        chars.extend(line("\r\n", 0.12, 0.0));
        chars.extend(line("and repair", 0.18, 14.0)); // a title over two lines
        chars.extend(line("\r\n", 0.18, 0.0));
        chars.extend(line("Huge figure label", 0.7, 30.0)); // big, but low on the slide
        assert_eq!(title_from_chars(&chars), "Bone homeostasis and repair");
        // Nothing at the top: the first line.
        let mut low = line("\r\n", 0.6, 0.0);
        low.extend(line("Only  text", 0.6, 10.0));
        low.extend(line("\r\n", 0.6, 0.0));
        low.extend(line("second line", 0.7, 10.0));
        assert_eq!(title_from_chars(&low), "Only text");
        assert_eq!(title_from_chars(&[]), "");
        let long = line(&"x".repeat(100), 0.1, 12.0);
        assert_eq!(title_from_chars(&long).chars().count(), TITLE_MAX + 1, "cut with …");
    }

    #[test]
    fn titles_of_the_test_decks() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium should load");
        let deck = |name: &str| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/decks").join(name);
            open(pdfium, &path, None).expect("opens")
        };
        let whole = (0.0, 0.0, 1.0, 1.0);
        let doc = deck("overlays.pdf");
        assert_eq!(page_title(&doc, 0, whole).as_deref(), Some("Overlay test deck"));
        assert_eq!(page_title(&doc, 1, whole).as_deref(), Some("Pause"));
        assert_eq!(page_title(&doc, 11, whole).as_deref(), Some("The end"));
        // Notes deck: only the slide half (left) is read.
        let doc = deck("notes-right.pdf");
        let left = (0.0, 0.0, 0.5, 1.0);
        assert_eq!(page_title(&doc, 1, left).as_deref(), Some("Second slide"));
        assert_eq!(page_title(&doc, 4, left).as_deref(), Some("Fourth slide"));
    }

    #[test]
    fn unlocked_pdf_opens_without_password() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium should load");
        let doc = open(pdfium, &test_data("plain.pdf"), None).expect("opens");
        assert_eq!(page_count(&doc), 2);
    }

    #[test]
    fn non_pdf_is_a_format_error() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium should load");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        match open(pdfium, &path, None) {
            Err(OpenError::Other(msg)) => assert!(msg.contains("not a valid PDF"), "{msg}"),
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("Cargo.toml should not open as a PDF"),
        }
    }

    use super::*;

    #[test]
    fn pdfium_loads() {
        let _guard = pdfium_lock();
        // Requires scripts/fetch-pdfium.* to have been run.
        if let Err(err) = instance() {
            panic!("{err}");
        }
    }

    /// Regression test: a pure blue page must come out as BGRA (blue byte first).
    /// Once the byte order was silently RGBA, which turned blue themes orange.
    #[test]
    fn renders_in_bgra_byte_order() {
        let _guard = pdfium_lock();
        let pdfium = instance().expect("PDFium");
        let mut document = pdfium.create_new_pdf().expect("new PDF");
        let size = PdfPagePaperSize::from_points(PdfPoints::new(100.0), PdfPoints::new(100.0));
        let mut page = document.pages_mut().create_page_at_end(size).expect("page");
        page.objects_mut()
            .create_path_object_rect(
                PdfRect::new_from_values(0.0, 0.0, 100.0, 100.0),
                None,
                None,
                Some(PdfColor::new(0, 0, 255, 255)),
            )
            .expect("blue rectangle");
        drop(page);

        let rendered = render_page(&document, 0, 10, 10).expect("render");
        assert_eq!((rendered.width, rendered.height), (10, 10));
        let centre = (5 * 10 + 5) * 4;
        assert_eq!(&rendered.bgra[centre..centre + 4], &[255, 0, 0, 255], "B, G, R, A");
    }

    /// The render thread opens, renders, answers errors, and skips requests for a document
    /// that was replaced.
    #[test]
    fn complete_pdfs_are_recognised() {
        let whole = std::fs::read(test_data("plain.pdf")).unwrap();
        assert!(looks_complete(&whole));
        assert!(!looks_complete(&whole[..whole.len() / 2]), "half written");
        assert!(!looks_complete(b""));
        assert!(looks_complete(b"%PDF-1.5 ... startxref 123\n%%EOF\r\n"));
    }

    #[test]
    fn render_thread_round_trip() {
        let _guard = pdfium_lock();
        let (tx, rx) = crossbeam_channel::unbounded();
        let renderer = Renderer::start(move |reply| {
            let _ = tx.send(reply);
        });
        let wait = Duration::from_secs(10);
        assert!(matches!(
            renderer.open(&test_data("locked.pdf"), None),
            Err(OpenError::PasswordRequired)
        ));
        let doc = renderer.open(&test_data("plain.pdf"), None).expect("opens");
        assert_eq!(doc.page_sizes.len(), 2);
        assert!(doc.page_sizes[0].0 > 0.0);

        let request = RenderRequest {
            doc: doc.id,
            page: 1,
            width: 30,
            height: 20,
        };
        renderer.want(vec![request], 0);
        match rx.recv_timeout(wait).expect("an answer") {
            RenderReply::Rendered { request: r, page, .. } => {
                assert_eq!(r, request);
                assert_eq!((page.width, page.height), (30, 20));
                assert_eq!(page.bgra.len(), 30 * 20 * 4);
            }
            other => panic!("{other:?}"),
        }

        // A page that doesn't exist comes back as an error.
        renderer.want(vec![RenderRequest { page: 9, ..request }], 2);
        assert!(matches!(rx.recv_timeout(wait), Ok(RenderReply::Failed { .. })));

        // A failed open keeps the document ...
        assert!(renderer.open(&test_data("locked.pdf"), Some("wrong")).is_err());
        renderer.want(vec![request], 2);
        assert!(matches!(rx.recv_timeout(wait), Ok(RenderReply::Rendered { .. })));
        // ... a successful one replaces it, and requests for the old one are skipped.
        let doc2 = renderer.open(&test_data("plain.pdf"), None).expect("opens again");
        assert_ne!(doc2.id, doc.id);
        renderer.want(vec![request, RenderRequest { doc: doc2.id, ..request }], 3);
        match rx.recv_timeout(wait).expect("an answer") {
            RenderReply::Rendered { request: r, .. } => assert_eq!(r.doc, doc2.id, "old one skipped"),
            other => panic!("{other:?}"),
        }

        // A new wish list replaces the old one: of the first list at most the page that
        // was already being rendered comes back, then the whole second list, in order.
        let big = |page| RenderRequest {
            doc: doc2.id,
            page,
            width: 1500,
            height: 1000,
        };
        let first = [big(0), big(1), big(0)];
        let second = [RenderRequest { width: 31, ..big(1) }, RenderRequest { width: 32, ..big(0) }];
        renderer.want(first.to_vec(), 4);
        renderer.want(second.to_vec(), 4);
        let mut got = Vec::new();
        while got.len() < 4 {
            match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(RenderReply::Rendered { request, .. }) => got.push(request),
                Ok(other) => panic!("{other:?}"),
                Err(_) => break,
            }
        }
        let tail: Vec<_> = got.iter().copied().filter(|r| r.width < 100).collect();
        assert_eq!(tail, second, "second list complete and in order: {got:?}");
        assert!(got.len() <= 3, "at most one page of the first list: {got:?}");

        // A page whose reply the caller hasn't seen yet isn't rendered again; once the
        // caller has seen it, asking again renders it again.
        let small = RenderRequest { width: 33, ..big(1) };
        renderer.want(vec![small], 99);
        let first_seq = match rx.recv_timeout(wait).expect("an answer") {
            RenderReply::Rendered { seq, request, .. } if request == small => seq,
            other => panic!("{other:?}"),
        };
        renderer.want(vec![small], first_seq - 1);
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "not rendered twice");
        renderer.want(vec![small], first_seq);
        assert!(
            matches!(rx.recv_timeout(wait), Ok(RenderReply::Rendered { request, .. }) if request == small),
            "rendered again once seen"
        );
        drop(renderer); // joins the thread
    }

    #[test]
    fn row_padding_is_removed() {
        // 2x2 pixels, stride 12 bytes (4 bytes padding per row).
        let mut raw = Vec::new();
        for row in 0..2u8 {
            raw.extend_from_slice(&[row; 8]);
            raw.extend_from_slice(&[0xFF; 4]);
        }
        assert_eq!(remove_row_padding(raw, 2, 2), [[0u8; 8], [1u8; 8]].concat());
    }

    #[test]
    fn unpadded_rows_are_unchanged() {
        let raw: Vec<u8> = (0..32).collect();
        assert_eq!(remove_row_padding(raw.clone(), 4, 2), raw);
    }
}
