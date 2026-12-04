//! `ApplicationHandler`: windows, events, redraw, start screen ↔ presenting (plan.md §3).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, Modifiers, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId, WindowLevel};

use crate::gpu::egui_layer::{EguiFrame, EguiLayer};
use crate::gpu::slide_pass::{BAR_COLOR, Crop, PixelRect, SlideDraw, SlidePass, SlideTexture, letterbox};
use crate::gpu::{Gpu, WindowSurface};
use crate::config::{PdfOptions, Settings};
use crate::input::{Action, KeyInput};
use crate::monitors::{self, Monitor};
use crate::notes::beamer::{self, NotesSide, Part};
use crate::notes::sidecar::{self, NotesFile};
use crate::render::RenderedPage;
use crate::render::cache::Lru;
use crate::render::pdfium::{OpenError, RenderReply, RenderRequest, Renderer};
use crate::ui::menu::MenuView;
use crate::ui::dialogs::{Confirm, ConfirmChoice};
use crate::ui::{dialogs, identify, settings};
use crate::ui::monitor_picker::Screens;
use crate::ui::prepare::{self, PrepareAction};
use crate::ui::presenter::{self, Nav, NotesEdit};
use crate::state::{self, Cover, Navigation, NextPreview, Slides, Timer, TimerState};
use crate::ui::start::{self, Loaded, StartAction};
use crate::state::Urgency;

/// After a resize, wait this long without further resizing before re-rendering the page
/// sharp. Until then the previous render is scaled.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(150);

/// Size limit of the page cache (rendered pages in memory): about 30 pages for a 1080p
/// beamer, plus the smaller presenter sizes.
const PAGE_CACHE_BYTES: usize = 384 << 20;
/// Size limit of each window's texture cache (GPU memory).
const TEXTURE_CACHE_BYTES: usize = 128 << 20;
/// The quick placeholder is rendered at this fraction of the width and height.
const PLACEHOLDER_SCALE: u32 = 4;

/// Bytes of a BGRA image (CPU) or texture (GPU).
fn texture_bytes(width: u32, height: u32) -> usize {
    width as usize * height as usize * 4
}

/// Uploads `part` of a rendered page (the slide half of a page with notes, or all of it).
fn upload_part(pass: &SlidePass, gpu: &Gpu, page: &RenderedPage, part: Part) -> SlideTexture {
    let crop = part.crop(page.width, page.height);
    pass.upload_crop(gpu, page.width, page.height, &page.bgra, crop, true)
}

/// Where a slot's new page came from (for the render overlay).
#[derive(Debug, Clone, Copy)]
enum Source {
    /// Already on the GPU.
    Texture,
    /// From the page cache, uploaded.
    Memory,
    /// Another size of the same page, until the sharp one arrives.
    Placeholder,
    /// Just rendered: the presenter waited for it.
    Rendered,
}

impl Source {
    fn describe(self) -> &'static str {
        match self {
            Source::Texture => "from the texture cache",
            Source::Memory => "from the page cache",
            Source::Placeholder => "as a placeholder",
            Source::Rendered => "just rendered",
        }
    }
}

/// Watches the folder of `pdf` (not the files: editors, LaTeX tools and our own save
/// replace them by renaming) and reports changes to the PDF and to its notes file.
fn watch_files(pdf: &std::path::Path, proxy: EventLoopProxy<AppEvent>) -> Option<notify::RecommendedWatcher> {
    use notify::Watcher;
    let notes = sidecar::path_for(pdf);
    let notes_name = notes.file_name()?.to_owned();
    let pdf_name = pdf.file_name()?.to_owned();
    let folder = notes.parent()?.to_owned();
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        if event.kind.is_access() {
            return;
        }
        let names = || event.paths.iter().filter_map(|p| p.file_name());
        if names().any(|n| n == notes_name) {
            let _ = proxy.send_event(AppEvent::NotesFileChanged);
        }
        if names().any(|n| n.eq_ignore_ascii_case(&pdf_name)) {
            let _ = proxy.send_event(AppEvent::PdfChanged);
        }
    });
    match watcher.and_then(|mut w| w.watch(&folder, notify::RecursiveMode::NonRecursive).map(|()| w)) {
        Ok(w) => Some(w),
        Err(err) => {
            // Notes still load when a talk starts; only live updates are missing.
            log::warn!("Can't watch {} for changes to the PDF and notes: {err}", folder.display());
            None
        }
    }
}

/// A hash of a file's bytes (to see whether a changed PDF really changed).
fn hash_of(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// The note edited in the presenter's notes panel this frame.
struct EditTarget {
    /// The current page, and the page whose title goes into a new note's heading.
    page: u16,
    title_page: u16,
    label: String,
    step: Option<u16>,
    text: String,
}

/// What Prepare mode shows this frame (see `ui::prepare::View`).
struct PrepareInfo {
    file_name: String,
    count: u16,
    /// The selected slide's label (what its notes are filed under).
    label: String,
    aspect: f32,
    /// For each slide: it has a note (its own or a step's).
    has_note: Vec<bool>,
    /// Save indicator text and whether it's an error.
    status: (String, bool),
    /// Pages of the selected slide, the step being edited, and which have a note
    /// (index 0: the whole slide, then steps 1, 2, …).
    steps: u16,
    step: Option<u16>,
    step_has_note: Vec<bool>,
    /// The page shown large: the step's, or the slide's last.
    page: u16,
    /// Notes whose slide is no longer in the PDF.
    orphans: Vec<prepare::Orphan>,
}

/// Counters for the render overlay.
#[derive(Default)]
struct RenderStats {
    renders: u32,
    total_ms: f64,
    last_ms: f64,
    /// Page changes in a slot, by where the new page came from.
    texture: u32,
    memory: u32,
    placeholder: u32,
    waited: u32,
}

impl RenderStats {
    fn rendered(&mut self, took: Duration) {
        self.last_ms = took.as_secs_f64() * 1000.0;
        self.total_ms += self.last_ms;
        self.renders += 1;
    }

    fn count(&mut self, source: Source) {
        match source {
            Source::Texture => self.texture += 1,
            Source::Memory => self.memory += 1,
            Source::Placeholder => self.placeholder += 1,
            Source::Rendered => self.waited += 1,
        }
    }
}

const APP_NAME: &str = "Lectern";
/// How often the monitor list is re-checked for plugged-in or removed screens.
const MONITOR_POLL: Duration = Duration::from_secs(2);
/// How long "Identify screens" shows the numbers.
const IDENTIFY_TIME: Duration = Duration::from_secs(3);
/// Notes are saved this long after typing stops.
const NOTES_SAVE_DELAY: Duration = Duration::from_secs(1);
/// After the watcher reports a change to the notes file, wait this long for more.
const NOTES_SETTLE: Duration = Duration::from_millis(300);
/// After the watcher reports a change to the PDF, wait this long for more (LaTeX writes
/// it in many pieces).
const PDF_SETTLE: Duration = Duration::from_millis(500);
/// A PDF still being written (or unreadable) is tried again this much later, this often.
const PDF_RETRY: Duration = Duration::from_secs(1);
const PDF_RETRIES: u8 = 30;
/// After a failed save, the next try comes this much later (plus the save delay).
const NOTES_RETRY: Duration = Duration::from_secs(4);

/// An open PDF and the current page. (Moves into `state.rs` in step 18.)
struct Presentation {
    path: PathBuf,
    /// The document on the render thread (requests name it).
    doc: u64,
    /// Page sizes in PDF points, for the layout (the document itself is on the render thread).
    page_sizes: Vec<(f32, f32)>,
    /// Which page the presenter and the audience see, and the logical slides.
    nav: Navigation,
    /// Beamer notes on the pages (`show notes on second screen`): where they are (the
    /// choice from the start screen, or what detection found).
    notes: Option<NotesSide>,
    /// What detection found from the page shape.
    detected_notes: Option<NotesSide>,
    /// The notes file next to the PDF (`talk.notes.md`), if there is one.
    notes_file: Option<NotesFile>,
    /// When the notes were last changed in the app, while not saved yet. Autosave waits
    /// until typing stopped for [`NOTES_SAVE_DELAY`]; the file isn't re-read over them.
    notes_changed: Option<Instant>,
    /// How the last save went: `Ok` saved, `Err` the problem (shown in Prepare mode).
    notes_saved: Option<Result<(), String>>,
    /// The notes file's text as last read or written by the app: a change on disk to
    /// anything else came from outside.
    notes_disk: Option<String>,
    /// Watches the PDF's folder for changes to the PDF and the notes file (dropped with
    /// the PDF).
    watcher: Option<notify::RecommendedWatcher>,
    /// The password the PDF was opened with, for reloading it (in memory only).
    password: Option<String>,
    /// Hash of the file's bytes as last opened: a change event with the same content
    /// (e.g. LaTeX touching an unchanged file) doesn't reload.
    pdf_hash: u64,
    /// The file changed outside while edits here weren't saved: the user is asked which
    /// version to keep, and nothing is saved until then.
    notes_conflict: bool,
}

impl Presentation {
    /// Opens the PDF on the render thread. `password: None` tries an empty password
    /// (enough for permission-only encryption).
    fn open(renderer: &Renderer, path: PathBuf, password: Option<&str>) -> Result<Self, OpenError> {
        let bytes = crate::render::pdfium::read_file(&path)?;
        Self::from_bytes(renderer, path, bytes, password)
    }

    /// Opens the PDF read into `bytes` (see [`Self::open`]).
    fn from_bytes(renderer: &Renderer, path: PathBuf, bytes: Vec<u8>, password: Option<&str>) -> Result<Self, OpenError> {
        let pdf_hash = hash_of(&bytes);
        let info = renderer.open_bytes(&path, bytes, password)?;
        let page_count = u16::try_from(info.page_sizes.len()).unwrap_or(u16::MAX);
        let notes_shape = info
            .page_sizes
            .first()
            .is_some_and(|&(w, h)| state::notes_shape(w, h));
        let slides = Slides::from_labels(&info.labels, notes_shape);
        let notes = info.page_sizes.first().and_then(|&(w, h)| beamer::detect(w, h));
        log::info!(
            "Opened {} ({page_count} pages, {} slides{})",
            path.display(),
            slides.count(),
            notes.map_or(String::new(), |side| format!(", Beamer notes {side:?}"))
        );
        Ok(Self {
            path,
            doc: info.id,
            page_sizes: info.page_sizes,
            nav: Navigation::with_slides(slides),
            notes,
            detected_notes: notes,
            notes_file: None,
            notes_changed: None,
            notes_saved: None,
            notes_disk: None,
            watcher: None,
            password: password.map(str::to_owned),
            pdf_hash,
            notes_conflict: false,
        })
    }

    /// (Re)reads `talk.notes.md` next to the PDF (see [`Self::use_notes_text`]).
    fn load_notes_file(&mut self, renderer: &Renderer) {
        match sidecar::read_for(&self.path) {
            Ok(Some(text)) => self.use_notes_text(text, renderer),
            Ok(None) => {
                self.notes_file = None;
                self.notes_disk = None;
            }
            Err(err) => {
                log::warn!("Could not read {}: {err}", sidecar::path_for(&self.path).display());
                self.notes_file = None;
                self.notes_disk = None;
            }
        }
    }

    /// Takes the notes file's `text` as the notes. Notes whose slide moved (the deck
    /// changed) are put back on it by title (`NotesFile::rematch`); then the file is saved
    /// with the new labels.
    fn use_notes_text(&mut self, text: String, renderer: &Renderer) {
        let mut file = NotesFile::parse(&text);
        let labels = self.slide_labels();
        let part = self.slide_part().fraction();
        let moved = file.rematch(&labels, |s| {
            renderer.title(self.doc, self.slide_page(s as u16), part).unwrap_or_default()
        });
        for line in &moved {
            log::info!("{line}");
        }
        let orphans = file.orphans(&labels).len();
        log::info!(
            "Notes for {} slide(s) from {}{}",
            file.count(),
            sidecar::path_for(&self.path).display(),
            if orphans > 0 { format!(" ({orphans} orphaned)") } else { String::new() }
        );
        self.notes_file = Some(file);
        self.notes_disk = Some(text);
        self.notes_changed = (!moved.is_empty()).then(Instant::now);
    }

    /// The labels notes are filed under, one per logical slide.
    fn slide_labels(&self) -> Vec<String> {
        let slides = self.nav.slides();
        (0..slides.count()).map(|s| self.note_label(slides.pages(s).start)).collect()
    }

    /// Writes unsaved notes to `talk.notes.md` (temporary file + rename). Nothing to do
    /// when nothing changed. A failure is logged, shown in Prepare mode and tried again a
    /// little later.
    fn save_notes(&mut self) {
        if self.notes_changed.is_none() || self.notes_conflict {
            return;
        }
        let Some(file) = self.notes_file.as_ref() else {
            self.notes_changed = None;
            return;
        };
        match file.save_for(&self.path) {
            Ok((path, text)) => {
                log::info!("Saved notes for {} slide(s) to {}", file.count(), path.display());
                self.notes_changed = None;
                self.notes_saved = Some(Ok(()));
                self.notes_disk = Some(text);
            }
            Err(err) => {
                log::warn!("Could not save {}: {err}", sidecar::path_for(&self.path).display());
                self.notes_changed = Some(Instant::now() + NOTES_RETRY);
                self.notes_saved = Some(Err(err.to_string()));
            }
        }
    }

    /// Saves before the PDF closes (quit, close, another PDF). If the "which version"
    /// question is still open, the file keeps the outside version and the app's notes go
    /// to `talk.notes.mine.md` next to it, so neither is lost.
    fn save_notes_on_close(&mut self) {
        if !self.notes_conflict {
            self.save_notes();
            return;
        }
        let Some(file) = self.notes_file.as_ref() else {
            return;
        };
        let name = self.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let mine = sidecar::path_for(&self.path).with_extension("mine.md");
        match std::fs::write(&mine, file.to_markdown(&name)) {
            Ok(()) => log::info!("Notes question unanswered: the app's notes were saved to {}", mine.display()),
            Err(err) => log::warn!("Could not save the app's notes to {}: {err}", mine.display()),
        }
    }

    /// The save indicator in Prepare mode, and whether it is an error.
    fn notes_status(&self) -> (String, bool) {
        let file = sidecar::path_for(&self.path);
        let name = file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        match (&self.notes_saved, self.notes_changed) {
            (Some(Err(err)), _) => (format!("Could not save {name}: {err}"), true),
            (_, Some(_)) => ("Saving …".to_owned(), false),
            (Some(Ok(())), None) => (format!("Saved to {name}"), false),
            (None, None) => (format!("Saved automatically to {name}"), false),
        }
    }

    /// The label notes are filed under for the slide that `page` belongs to: its first
    /// page's label, or its 1-based page number without labels.
    fn note_label(&self, page: u16) -> String {
        let slides = self.nav.slides();
        let start = slides.pages(slides.slide_of(page)).start;
        slides
            .label(start)
            .map_or_else(|| (start + 1).to_string(), str::to_owned)
    }

    /// The page shown for logical slide `slide` in Prepare mode: its last (fully built).
    fn slide_page(&self, slide: u16) -> u16 {
        self.nav.slides().pages(slide).end.saturating_sub(1)
    }

    /// Which step (1-based page) of its slide `page` is.
    fn step_of(&self, page: u16) -> u16 {
        let slides = self.nav.slides();
        page.saturating_sub(slides.pages(slides.slide_of(page)).start) + 1
    }

    /// The note shown with `page`: the note of its overlay step if it has one, else the
    /// note of its slide.
    fn note(&self, page: u16) -> Option<&str> {
        let file = self.notes_file.as_ref()?;
        let label = self.note_label(page);
        file.note(&label, Some(self.step_of(page))).or_else(|| file.get(&label))
    }

    /// The notes panel's text when there's nothing to show for the current slide.
    fn no_notes_text(&self) -> String {
        let file = sidecar::path_for(&self.path);
        let name = file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if self.notes_file.is_some() {
            format!("No note for this slide in {name}.")
        } else {
            format!(
                "No notes. Write them in {name} next to the PDF, one section per slide:\n\n\
                 ## {}\nWhat to say on this slide …\n\n\
                 Or write them in the app: \"Edit notes…\" on the start screen, or \
                 \"Edit\" above during a rehearsal. \
                 Beamer notes: choose the layout on the start screen.",
                self.note_label(self.nav.current())
            )
        }
    }

    /// The part of each page that is the slide (what the audience sees).
    fn slide_part(&self) -> Part {
        self.notes.map_or(Part::Whole, NotesSide::slide_part)
    }

    /// Height / width of the slide part of page `index` (for the presenter layout).
    fn slide_aspect(&self, index: u16) -> Option<f32> {
        let (w, h) = self.page_size(index)?;
        let (w, h) = self.slide_part().size_of(w, h);
        (w > 0.0).then(|| h / w)
    }

    /// Height / width of the notes part of page `index`, if the pages have notes.
    fn notes_aspect(&self, index: u16) -> Option<f32> {
        let (w, h) = self.page_size(index)?;
        let (w, h) = self.notes?.notes_part().size_of(w, h);
        (w > 0.0).then(|| h / w)
    }

    /// Size of page `index` in PDF points (`None` if unknown).
    fn page_size(&self, index: u16) -> Option<(f32, f32)> {
        self.page_sizes
            .get(usize::from(index))
            .copied()
            .filter(|&(w, h)| w > 0.0 && h > 0.0)
    }

    fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn window_title(&self) -> String {
        let name = self.file_name();
        format!(
            "{name} — {}/{} — {APP_NAME}",
            self.nav.current() + 1,
            self.nav.page_count()
        )
    }
}

/// Background of the presenter view (dark grey, linear colour for the sRGB surface).
const PRESENTER_BACKGROUND: wgpu::Color = wgpu::Color {
    r: 0.009,
    g: 0.009,
    b: 0.009,
    a: 1.0,
};

/// A place in a window where a page is drawn: the whole beamer window, or the current /
/// next slide in the presenter view.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    page: u16,
    /// Which part of the page: the slide or notes half of a page with Beamer notes, else
    /// all of it.
    part: Part,
    /// The presenter's "Next" preview (its page follows the next-preview rule when pages
    /// are rendered ahead); otherwise the slot shows the current page.
    next: bool,
    /// Physical pixels.
    area: PixelRect,
    /// Prepare mode's magnifier: the part of the page shown, and how much bigger the page
    /// is rendered for it (1 = fitted).
    crop: Crop,
    zoom: f32,
}

/// Prepare mode's magnifier renders the page at most this many pixels across or down.
const MAX_ZOOM_PIXELS: f32 = 4096.0;

impl Slot {
    /// A slot showing all of `page` (no magnifier).
    fn new(page: u16, part: Part, next: bool, area: PixelRect) -> Self {
        Self {
            page,
            part,
            next,
            area,
            crop: Crop::FULL,
            zoom: 1.0,
        }
    }

    /// The size the page is rendered at for this slot: the area, times the zoom (capped).
    fn render_area(&self) -> PixelRect {
        if self.zoom <= 1.0 {
            return self.area;
        }
        let (w, h) = (self.area.width as f32, self.area.height as f32);
        let zoom = self.zoom.min(MAX_ZOOM_PIXELS / w.max(1.0)).min(MAX_ZOOM_PIXELS / h.max(1.0)).max(1.0);
        PixelRect {
            width: (w * zoom).round() as u32,
            height: (h * zoom).round() as u32,
            ..self.area
        }
    }
}

/// The texture currently shown, and what it was rendered for (the page render it was cut
/// from, and which part).
struct ShownSlide {
    texture: Rc<SlideTexture>,
    page: u16,
    request: RenderRequest,
    part: Part,
}

/// What a window is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Start screen, later the presenter view. Has the UI. Closing it quits.
    Main,
    /// Shows only the slide, borderless fullscreen on the audience screen (the beamer).
    Audience,
    /// "Identify screens": shows the number of monitor `n` (index) for a few seconds.
    Identify(usize),
}

impl Role {
    /// Whether this window shows the slide. The main window only does while presenting
    /// (before that it is the start screen).
    fn shows_slide(self, presenting: bool) -> bool {
        match self {
            // The start screen shows a preview, the presenter view the current and next
            // page; the slots say where (none = nothing).
            Role::Main => true,
            Role::Audience => presenting,
            Role::Identify(_) => false,
        }
    }
}

/// Where the main window was before it moved to the presenter screen.
struct Geometry {
    position: Option<PhysicalPosition<i32>>,
    size: PhysicalSize<u32>,
    maximized: bool,
}

/// One window with its surface and what it currently shows.
///
/// Field order matters: Rust drops fields top to bottom; the egui renderer and textures
/// must go before the surface, and everything before the device (see `Graphics`).
struct AppWindow {
    role: Role,
    /// UI layer; only windows that show UI have one.
    egui: Option<EguiLayer>,
    /// The pages this window shows and where (set every frame).
    slots: Vec<Slot>,
    /// The texture for each slot (same index), once rendered.
    shown: Vec<Option<ShownSlide>>,
    /// Pages uploaded for this window (shown, shown before, or uploaded ahead), by page
    /// render and the part cut out of it.
    textures: Lru<(RenderRequest, Part), Rc<SlideTexture>>,
    /// Per window, because the pipeline is built for the surface's format.
    slide_pass: SlidePass,
    surface: WindowSurface,
    /// Set while the window is being resized; the sharp re-render happens after this instant.
    resize_settles_at: Option<Instant>,
    /// When egui asked for its next repaint (animations, tooltips).
    egui_repaint_at: Option<Instant>,
}

impl AppWindow {
    fn new(gpu: &Gpu, role: Role, surface: WindowSurface) -> Self {
        let egui = matches!(role, Role::Main | Role::Identify(_))
            .then(|| EguiLayer::new(gpu, &surface.window, surface.ui_format()));
        Self {
            role,
            egui,
            slots: Vec::new(),
            shown: Vec::new(),
            textures: Lru::new(TEXTURE_CACHE_BYTES),
            slide_pass: SlidePass::new(gpu, surface.format()),
            surface,
            resize_settles_at: None,
            egui_repaint_at: None,
        }
    }

    fn id(&self) -> WindowId {
        self.surface.window.id()
    }

    fn window(&self) -> &Window {
        &self.surface.window
    }
}

/// Everything that exists once the GPU is set up: one device for all windows.
///
/// Field order matters: the windows (surfaces, textures) must be dropped before the device.
struct Graphics {
    windows: Vec<AppWindow>,
    gpu: Gpu,
}

impl Graphics {
    fn index_of(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|w| w.id() == id)
    }

    fn main(&self) -> Option<&AppWindow> {
        self.windows.iter().find(|w| w.role == Role::Main)
    }

    fn redraw_all(&self) {
        for w in &self.windows {
            w.window().request_redraw();
        }
    }

    /// Forgets every window's rendered page (another PDF was opened or it was closed).
    fn clear_slides(&mut self) {
        for w in &mut self.windows {
            w.shown.clear();
            w.textures.clear();
        }
    }
}

/// Events sent to the event loop from other threads.
#[derive(Debug)]
pub enum AppEvent {
    /// The "Open PDF…" dialog closed (`None` = cancelled).
    FileChosen(Option<PathBuf>),
    /// The render thread finished (or failed) a page.
    Rendered(RenderReply),
    /// Something happened to the notes file on disk (maybe our own save).
    NotesFileChanged,
    /// Something happened to the PDF on disk (LaTeX rebuilt it, …).
    PdfChanged,
}

/// An error notice shown in the window until dismissed.
struct ErrorNotice {
    title: String,
    message: String,
}

/// A PDF waiting for its password.
///
/// The password only lives here while the prompt is open; it is never written anywhere.
struct PasswordPrompt {
    path: PathBuf,
    input: String,
    /// The last password was wrong.
    wrong: bool,
}

pub struct App {
    proxy: EventLoopProxy<AppEvent>,
    /// An error the app can't continue after; `main` shows it once the event loop has ended.
    pub fatal: Option<String>,
    /// PDF given on the command line / by the OS ("Open with"), opened once the window exists.
    initial_pdf: Option<PathBuf>,
    /// The open PDF, if any.
    presentation: Option<Presentation>,
    /// The PDFium thread: opens documents and renders pages.
    renderer: Renderer,
    /// Rendered pages in memory (LRU): what is shown or wanted soon (current, next,
    /// previous, …, at each window's sizes) and what was shown recently. A page change
    /// finds them here and shows them at once.
    pages: Lru<RenderRequest, RenderedPage>,
    /// For the render overlay.
    stats: RenderStats,
    /// The wish list last sent to the render thread (minus what came back since).
    wanted: Vec<RenderRequest>,
    /// Number of the last reply from the render thread (sent with each wish list).
    render_seen: u64,
    /// The render overlay is shown (Ctrl+D).
    debug_overlay: bool,
    /// The talk is running: slides on the audience screen, presenter view in the main
    /// window. Otherwise the main window shows the start screen.
    presenting: bool,
    /// Prepare mode: writing notes in the main window (instead of the start screen).
    preparing: bool,
    /// The logical slide selected in Prepare mode, and whether the list should scroll to it.
    prepare_slide: u16,
    prepare_scroll: bool,
    /// Prepare mode shows the formatted note instead of the text field.
    prepare_formatted: bool,
    /// Prepare mode edits the note of one overlay step (1-based) instead of the slide's.
    prepare_step: Option<u16>,
    /// Prepare mode: the orphaned notes window is open, and the orphan (index into the
    /// notes) whose "Delete" waits for confirmation.
    prepare_orphans: bool,
    prepare_delete: Option<usize>,
    /// Prepare mode's magnifier on the large slide (back to the whole slide on another
    /// slide).
    prepare_zoom: prepare::SlideZoom,
    /// The slide / notes split or the list width was dragged and isn't saved yet.
    prepare_sizes_unsaved: bool,
    /// The presenter view's Next / Notes split was dragged and isn't saved yet.
    presenter_sizes_unsaved: bool,
    /// When to look at the notes file after the watcher reported a change.
    notes_check_at: Option<Instant>,
    /// When to look at the PDF after the watcher reported a change (hot reload), and how
    /// often a PDF still being written was tried.
    pdf_check_at: Option<Instant>,
    pdf_retries: u8,
    /// The presenter's notes panel shows the note as a text field (rehearsal, or a talk
    /// after unlocking).
    notes_editing: bool,
    /// During a real talk the notes are locked until the lock is clicked.
    notes_unlocked: bool,
    /// Put the cursor into the notes panel's text field on the next frame.
    notes_focus: bool,
    /// The note being edited in the notes panel: page and step (`None`: the slide's note).
    /// Kept while on that page, so emptying a step's note doesn't switch to the slide's.
    notes_edit_target: Option<(u16, Option<u16>)>,
    /// Keep typing: the note field gets the focus after a slide change from the keyboard
    /// while it had it.
    prepare_focus: bool,
    /// "Start presentation" was chosen; done in `about_to_wait` (needs the event loop).
    start_requested: bool,
    /// The running talk is a rehearsal: no beamer window (unless "Slides in a window").
    rehearsal: bool,
    /// Rehearsal: open / close the slides window in `about_to_wait`.
    slides_window_requested: bool,
    /// "End the talk?" / "Quit?" is being asked (only during a talk).
    confirm: Option<Confirm>,
    /// Quit was confirmed (or nothing needed confirming); done in `about_to_wait`.
    quit_requested: bool,
    /// The key that is held down right now (the last one pressed, until it is released).
    held_key: Option<Key>,
    /// The talk was started or ended while this key was held: its auto-repeats are
    /// ignored until it is released (a held Enter would turn pages right after starting).
    ignore_repeats: Option<Key>,
    /// The main window's place before presenting, restored afterwards.
    start_geometry: Option<Geometry>,
    /// Keys of all windows go through here (one key map, typed page numbers).
    keys: KeyInput,
    /// Elapsed talk time (status bar).
    timer: Timer,
    /// The key bindings dialog is open (F1, Help menu).
    key_help: bool,
    /// The settings panel is open.
    settings_open: bool,
    /// The start screen's options for the open PDF (remembered per PDF).
    start_options: start::Options,
    /// Length of the running talk (countdown), from the options or the Timer menu.
    talk_length: Option<Duration>,
    /// The talk length dialog is open, with the minutes being typed.
    talk_dialog: Option<String>,
    /// Persisted settings (recent files, beamer per monitor setup, menu bar) and their file.
    settings: Settings,
    settings_path: Option<PathBuf>,
    /// Keeps the display and the system awake while presenting (released when dropped).
    keep_awake: Option<keepawake::KeepAwake>,
    /// The pointer is visible over the beamer until then (it was moved); `None` = hidden.
    cursor_hide_at: Option<Instant>,
    /// The monitor the slides are meant to be on during a talk.
    audience_target: Option<monitors::MonitorInfo>,
    /// That monitor was disconnected: the slides are hidden until it is back.
    beamer_lost: bool,
    /// The beamer is lost because Windows duplicates it with another screen.
    beamer_duplicated: bool,
    graphics: Option<Graphics>,
    /// A file is being dragged over the window.
    file_hovering: bool,
    /// The "Open PDF…" dialog should open once the current frame is drawn.
    open_dialog_requested: bool,
    /// The "Open PDF…" dialog is open (on its own thread).
    open_dialog_running: bool,
    error: Option<ErrorNotice>,
    password_prompt: Option<PasswordPrompt>,
    /// Connected monitors, left to right. Refreshed by `refresh_monitors`.
    monitors: Vec<Monitor>,
    /// When the monitor list is checked next (hotplug polling, plan.md §4).
    monitors_check_at: Instant,
    /// The audience monitor the user clicked in the picker (its system name, unique while
    /// it stays plugged in). `None`, or no longer connected: the default choice applies.
    audience_choice: Option<String>,
    /// While "Identify screens" numbers are shown: when they close.
    identify_until: Option<Instant>,
    /// Set by the UI, done in `about_to_wait` (creating windows needs the event loop).
    identify_requested: bool,
    modifiers: Modifiers,
}

impl App {
    pub fn new(initial_pdf: Option<PathBuf>, proxy: EventLoopProxy<AppEvent>) -> Self {
        let settings_path = Settings::path();
        let settings = settings_path
            .as_deref()
            .map_or_else(Settings::default, Settings::load);
        let renderer_proxy = proxy.clone();
        let renderer = Renderer::start(move |reply| {
            // Fails only when the event loop is gone (quitting).
            let _ = renderer_proxy.send_event(AppEvent::Rendered(reply));
        });
        Self {
            proxy,
            renderer,
            pages: Lru::new(PAGE_CACHE_BYTES),
            stats: RenderStats::default(),
            wanted: Vec::new(),
            render_seen: 0,
            debug_overlay: false,
            fatal: None,
            initial_pdf,
            presentation: None,
            presenting: false,
            preparing: false,
            prepare_slide: 0,
            prepare_scroll: false,
            prepare_formatted: false,
            prepare_step: None,
            prepare_orphans: false,
            prepare_delete: None,
            prepare_zoom: prepare::SlideZoom::default(),
            prepare_sizes_unsaved: false,
            presenter_sizes_unsaved: false,
            notes_check_at: None,
            pdf_check_at: None,
            pdf_retries: 0,
            notes_editing: false,
            notes_unlocked: false,
            notes_focus: false,
            notes_edit_target: None,
            prepare_focus: false,
            start_requested: false,
            rehearsal: false,
            slides_window_requested: false,
            confirm: None,
            quit_requested: false,
            held_key: None,
            ignore_repeats: None,
            start_geometry: None,
            keys: KeyInput::default(),
            timer: Timer::default(),
            key_help: false,
            settings_open: false,
            settings,
            settings_path,
            start_options: start::Options::default(),
            talk_length: None,
            talk_dialog: None,
            keep_awake: None,
            cursor_hide_at: None,
            audience_target: None,
            beamer_lost: false,
            beamer_duplicated: false,
            graphics: None,
            file_hovering: false,
            open_dialog_requested: false,
            open_dialog_running: false,
            error: None,
            password_prompt: None,
            monitors: Vec::new(),
            monitors_check_at: Instant::now(),
            audience_choice: None,
            identify_until: None,
            identify_requested: false,
            modifiers: Modifiers::default(),
        }
    }

    /// Writes the settings file (errors are logged: losing a setting is not worth a dialog).
    /// The slides go fullscreen the macOS "instant" way (setting; only on macOS).
    fn instant_fullscreen(&self) -> bool {
        cfg!(target_os = "macos") && self.settings.macos_instant_fullscreen
    }

    /// Takes over what the settings panel changed (it edits a copy every frame).
    fn apply_settings(&mut self, new: Settings) {
        if new == self.settings {
            return;
        }
        let old_default = self.settings.default_notes;
        let pointer_changed = new.hide_cursor_seconds != self.settings.hide_cursor_seconds;
        self.settings = new;
        // A PDF on the start screen without a notes choice of its own follows the default.
        if old_default != self.settings.default_notes
            && !self.presenting
            && let Some(p) = self.presentation.as_mut()
            && self.settings.pdf_options(&p.path.to_string_lossy()).notes.is_none()
            && self.start_options.notes == old_default
        {
            self.start_options.notes = self.settings.default_notes;
            p.notes = self.start_options.notes.resolve(p.detected_notes);
            log::info!("Notes layout follows the new default: {:?}", p.notes);
        }
        if pointer_changed && let Some(g) = self.graphics.as_ref() {
            // "Never": show it now; otherwise it hides after the next movement.
            let never = self.settings.hide_cursor_seconds == 0;
            for w in g.windows.iter().filter(|w| w.role == Role::Audience) {
                w.window().set_cursor_visible(never || self.cursor_hide_at.is_some());
            }
            if never {
                self.cursor_hide_at = None;
            }
        }
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    fn save_settings(&self) {
        let Some(path) = self.settings_path.as_deref() else {
            return;
        };
        match self.settings.save(path) {
            Ok(()) => log::info!("Settings saved to {}", path.display()),
            Err(err) => log::warn!("Could not save settings to {}: {err:#}", path.display()),
        }
    }

    /// Remembers `monitor` as the beamer for the current monitor setup.
    fn remember_beamer(&mut self, monitor: &monitors::MonitorInfo) {
        let infos: Vec<_> = self.monitors.iter().map(|m| m.info.clone()).collect();
        if self.settings.set_beamer(&monitors::setup_key(&infos), &monitor.key()) {
            log::info!("Beamer for this setup remembered: {}", monitor.key());
            self.save_settings();
        }
    }

    /// Writes the start screen's options for the open PDF into the settings (and the file,
    /// if they changed).
    fn store_start_options(&mut self) {
        let Some(p) = self.presentation.as_ref() else {
            return;
        };
        let o = self.start_options;
        let options = PdfOptions {
            talk_seconds: (o.talk_seconds > 0).then_some(o.talk_seconds),
            talk_minutes: None,
            start_page: (o.start_page > 1).then_some(o.start_page),
            rehearsal: o.rehearsal,
            // The settings' default is not stored, so the PDF follows when it changes.
            notes: (o.notes != self.settings.default_notes).then_some(o.notes),
        };
        if self
            .settings
            .set_pdf_options(&p.path.to_string_lossy(), options)
        {
            self.save_settings();
        }
    }

    /// Start (Enter, the start button): on the start page from the options.
    fn request_start(&mut self) {
        if self.presenting || self.presentation.is_none() {
            return;
        }
        if let Some(p) = self.presentation.as_mut()
            && p.notes_changed.is_none()
        {
            // Picks up notes written since the PDF was opened (in case watching missed it).
            p.load_notes_file(&self.renderer);
        }
        self.navigate(Action::GoTo(self.start_options.start_page.saturating_sub(1)));
        self.start_requested = true;
    }

    /// File > Recent files. A file that is gone is taken off the list.
    fn open_recent(&mut self, index: usize) {
        let Some(path) = self.settings.recent.get(index).cloned() else {
            return;
        };
        if !std::path::Path::new(&path).exists() {
            log::warn!("Recent file {path} no longer exists; removed from the list");
            self.settings.remove_recent(&path);
            self.save_settings();
            self.error = Some(ErrorNotice {
                title: "File not found".into(),
                message: format!("{path}\n\nIt was moved or deleted, so it was taken off the recent files."),
            });
            if let Some(g) = self.graphics.as_ref() {
                g.redraw_all();
            }
            return;
        }
        self.open_pdf(PathBuf::from(path));
    }

    /// Opens a PDF (shown on the start screen, or right away if a talk is running). A
    /// password-protected PDF opens the password prompt; on other failures an error notice
    /// is shown. Either way the current PDF stays until the new one is open.
    fn open_pdf(&mut self, path: PathBuf) {
        self.try_open(path, None);
    }

    fn try_open(&mut self, path: PathBuf, password: Option<&str>) {
        if self.graphics.is_none() {
            return;
        }
        self.password_prompt = None;
        match Presentation::open(&self.renderer, path.clone(), password) {
            Ok(p) => {
                if self.preparing {
                    self.preparing = false;
                }
                if let Some(old) = self.presentation.as_mut() {
                    old.save_notes_on_close();
                }
                self.pages.clear();
                self.stats = RenderStats::default();
                if let Some(g) = self.graphics.as_mut() {
                    g.windows.iter_mut().for_each(|w| w.textures.clear());
                }
                self.wanted.clear();
                self.store_start_options();
                let o = self.settings.pdf_options(&path.to_string_lossy());
                self.start_options = start::Options {
                    talk_seconds: o.talk_length().unwrap_or(0),
                    start_page: o.start_page.unwrap_or(1).clamp(1, p.nav.page_count().max(1)),
                    rehearsal: o.rehearsal,
                    notes: o.notes.unwrap_or(self.settings.default_notes),
                };
                if let Some(g) = self.graphics.as_mut() {
                    g.clear_slides();
                }
                let mut p = p;
                p.notes = self.start_options.notes.resolve(p.detected_notes);
                p.load_notes_file(&self.renderer);
                p.watcher = watch_files(&p.path, self.proxy.clone());
                self.notes_check_at = None;
                self.pdf_check_at = None;
                self.prepare_delete = None;
                self.presentation = Some(p);
                self.error = None;
                self.update_titles();
                self.settings.add_recent(&path);
                self.save_settings();
            }
            Err(OpenError::PasswordRequired) => {
                // `None` (empty password) failing is the normal first try, not a mistake.
                let wrong = password.is_some();
                log::info!(
                    "{} needs a password{}",
                    path.display(),
                    if wrong { " (wrong one given)" } else { "" }
                );
                self.password_prompt = Some(PasswordPrompt {
                    path,
                    input: String::new(),
                    wrong,
                });
            }
            Err(OpenError::Other(err)) => {
                log::warn!("Could not open {}: {err}", path.display());
                self.error = Some(ErrorNotice {
                    title: format!("Could not open \"{}\"", file_name(&path)),
                    message: err,
                });
            }
        }
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Esc / Ctrl+W / ✕: while presenting, asks "End the talk?" (confirmed, the start screen
    /// comes back with the PDF still loaded); on the start screen, closes the PDF.
    fn close_presentation(&mut self) {
        if self.presenting {
            self.ask(Confirm::EndTalk);
            return;
        }
        self.store_start_options();
        self.preparing = false;
        self.notes_check_at = None;
        self.pdf_check_at = None;
        let Some(mut p) = self.presentation.take() else {
            return;
        };
        p.save_notes_on_close();
        self.renderer.close();
        self.pages.clear();
        self.wanted.clear();
        log::info!("Closed {}", p.path.display());
        if let Some(g) = self.graphics.as_mut() {
            // The textures still show the old page; free them.
            g.clear_slides();
            g.redraw_all();
        }
        self.update_titles();
    }

    /// Opens a confirmation dialog in the presenter window (and brings that window forward,
    /// e.g. after Alt+F4 on the beamer).
    fn ask(&mut self, what: Confirm) {
        log::info!("Asking: {what:?}");
        self.confirm = Some(what);
        if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
            main.window().focus_window();
            main.window().request_redraw();
        }
    }

    /// Q / Ctrl+Q / File ▸ Quit / closing the main window: asks during a talk.
    fn quit(&mut self) {
        if self.presenting {
            self.ask(Confirm::Quit);
        } else {
            self.quit_requested = true;
        }
    }

    /// The answer to the confirmation dialog.
    fn resolve_confirm(&mut self, choice: ConfirmChoice) {
        log::info!("Confirmation: {choice:?}");
        self.confirm = None;
        match choice {
            ConfirmChoice::EndTalk => self.stop_presentation(),
            ConfirmChoice::Quit => self.quit_requested = true,
            ConfirmChoice::Keep => {}
        }
        if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
            main.window().request_redraw();
        }
    }

    /// A key while the confirmation is open: the key that opened it confirms, page and
    /// screen keys keep presenting and do what they say (a clicker keeps working), any
    /// other key keeps presenting. Modifier keys alone and held-down repeats are ignored
    /// (holding Esc must not confirm).
    fn confirm_key(&mut self, key: &Key, repeat: bool) {
        let Some(what) = self.confirm else {
            return;
        };
        if repeat
            || matches!(
                key,
                Key::Named(
                    NamedKey::Shift
                        | NamedKey::Control
                        | NamedKey::Alt
                        | NamedKey::AltGraph
                        | NamedKey::Super
                        | NamedKey::Meta
                        | NamedKey::CapsLock
                )
            )
        {
            return;
        }
        self.keys.clear();
        let action = self.keys.key(key, self.modifiers.state(), self.presenting);
        self.keys.clear();
        match (what, action) {
            (Confirm::EndTalk, Some(Action::ClosePresentation)) => {
                self.resolve_confirm(ConfirmChoice::EndTalk);
            }
            (Confirm::Quit, Some(Action::Quit)) => self.resolve_confirm(ConfirmChoice::Quit),
            (
                _,
                Some(
                    a @ (Action::NextPage
                    | Action::NextSlide
                    | Action::PreviousPage
                    | Action::PreviousSlide
                    | Action::FirstPage
                    | Action::LastPage
                    | Action::Black
                    | Action::White
                    | Action::Freeze),
                ),
            ) => {
                self.resolve_confirm(ConfirmChoice::Keep);
                self.perform(a);
            }
            _ => self.resolve_confirm(ConfirmChoice::Keep),
        }
    }

    /// Window titles: the main window shows file and page, the audience window says what it is.
    fn update_titles(&self) {
        let Some(g) = self.graphics.as_ref() else {
            return;
        };
        let main_title = match self.presentation.as_ref() {
            Some(p) if self.preparing => format!("Prepare notes — {} — {APP_NAME}", p.file_name()),
            Some(p) => p.window_title(),
            None => APP_NAME.to_owned(),
        };
        for w in &g.windows {
            match w.role {
                Role::Main => w.window().set_title(&main_title),
                Role::Audience if self.rehearsal => {
                    w.window().set_title(&format!("Slides (rehearsal) — {APP_NAME}"));
                }
                Role::Audience => w.window().set_title(&format!("Audience — {APP_NAME}")),
                Role::Identify(_) => {}
            }
        }
    }

    /// "Start presentation": the audience window goes borderless fullscreen on the chosen
    /// monitor (never exclusive fullscreen, plan.md §4), and the main window becomes the
    /// presenter view, maximised on the presenter monitor. With one monitor both share it.
    fn start_presentation(&mut self, event_loop: &ActiveEventLoop) {
        if self.presenting || self.presentation.is_none() {
            return;
        }
        let infos: Vec<monitors::MonitorInfo> =
            self.monitors.iter().map(|m| m.info.clone()).collect();
        let start_screen = self
            .graphics
            .as_ref()
            .and_then(Graphics::main)
            .and_then(|w| monitors::index_of_window(&self.monitors, w.window()));
        let Some(audience) = self.audience_monitor(&infos, start_screen) else {
            self.error = Some(ErrorNotice {
                title: "No screen found".to_owned(),
                message: "The system reports no monitors, so there is nowhere to show the slides."
                    .to_owned(),
            });
            return;
        };
        let rehearsal = self.start_options.rehearsal;
        let presenter = if rehearsal {
            start_screen
        } else {
            monitors::presenter_screen(&infos, Some(audience), start_screen)
        };
        let target = self.monitors[audience].clone();
        if !rehearsal {
            self.remember_beamer(&target.info);
        }
        self.store_start_options();
        let seconds = self.start_options.talk_seconds;
        self.talk_length = (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)));
        let instant = self.instant_fullscreen();
        let Some(g) = self.graphics.as_mut() else {
            return;
        };

        if !rehearsal {
            let target_rect = target.info.desktop_rect();
            let mut attributes = Window::default_attributes()
                .with_title(format!("Audience — {APP_NAME}"))
                .with_window_icon(crate::icon::window_icon())
                .with_decorations(false)
                .with_position(monitors::desktop_position(target_rect.0, target_rect.1))
                .with_inner_size(monitors::desktop_size(target_rect.2, target_rect.3));
            if !instant {
                attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(Some(target.handle.clone()))));
            }
            let surface = event_loop
                .create_window(attributes)
                .map_err(anyhow::Error::from)
                .and_then(|window| WindowSurface::new(&g.gpu, Arc::new(window)));
            let surface = match surface {
                Ok(surface) => surface,
                Err(err) => {
                    log::error!("Could not open the audience window: {err:#}");
                    self.error = Some(ErrorNotice {
                        title: "Could not start the presentation".to_owned(),
                        message: format!("{err:#}"),
                    });
                    return;
                }
            };
            if instant {
                fullscreen_on(&surface.window, &target, true);
            }
            surface.window.set_cursor_visible(self.settings.hide_cursor_seconds == 0);
            let window = AppWindow::new(&g.gpu, Role::Audience, surface);
            window.window().request_redraw();
            g.windows.push(window);
        }

        // The presenter view: remember where the start window was, then maximise it on the
        // presenter screen (unless that is the audience screen: rehearsal on one monitor).
        if let Some(main) = g.windows.iter_mut().find(|w| w.role == Role::Main) {
            main.shown.clear();
            main.slots.clear();
            let window = main.window();
            self.start_geometry = Some(Geometry {
                position: window.outer_position().ok(),
                size: window.inner_size(),
                maximized: window.is_maximized(),
            });
            if rehearsal {
                window.set_maximized(true);
            } else if let Some(p) = presenter.filter(|&p| p != audience) {
                maximise_on(window, &self.monitors[p].info);
            }
            window.focus_window();
        }
        if rehearsal {
            log::info!(
                "Rehearsal started on {}",
                presenter.map_or("?".to_owned(), |p| self.monitors[p].info.name.clone())
            );
        } else {
            log::info!(
                "Presentation started: audience on {} ({}), presenter on {}",
                target.info.name,
                target.info.system_name,
                presenter.map_or("?".to_owned(), |p| self.monitors[p].info.name.clone())
            );
        }
        self.presenting = true;
        self.ignore_repeats = self.held_key.clone();
        self.rehearsal = rehearsal;
        self.confirm = None;
        self.timer.reset();
        self.notes_editing = false;
        self.notes_unlocked = false;
        self.notes_edit_target = None;
        self.audience_target = (!rehearsal).then(|| target.info.clone());
        self.beamer_lost = false;
        self.beamer_duplicated = false;
        if let Some(p) = self.presentation.as_mut() {
            p.nav.reset_view();
        }
        self.keys.clear();
        self.cursor_hide_at = None;
        self.keep_awake = keepawake::Builder::default()
            .display(true)
            .idle(true)
            .reason("Presentation running")
            .app_name(APP_NAME)
            .app_reverse_domain("io.github.lectern")
            .create()
            .inspect_err(|err| log::warn!("Could not keep the screen awake: {err}"))
            .ok();
        if self.keep_awake.is_some() {
            log::info!("Keeping the screen awake");
        }
        self.update_titles();
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Index of the monitor the window with `role` is (mostly) on.
    fn monitor_of(&self, role: Role) -> Option<usize> {
        let w = self.graphics.as_ref()?.windows.iter().find(|w| w.role == role)?;
        monitors::index_of_window(&self.monitors, w.window())
    }

    /// S: the slides go to the presenter's screen and the presenter view to the beamer's.
    fn swap_screens(&mut self) {
        if !self.presenting || self.rehearsal {
            return;
        }
        let (Some(audience), Some(presenter)) =
            (self.monitor_of(Role::Audience), self.monitor_of(Role::Main))
        else {
            return;
        };
        if audience == presenter {
            log::info!("Swap screens: both windows are on the same screen");
            return;
        }
        self.place_windows(presenter, audience);
    }

    /// M: the slides go to the next monitor (left to right, wrapping). If that is the
    /// presenter's screen, the presenter view moves to where the slides were.
    fn next_monitor(&mut self) {
        if !self.presenting || self.rehearsal {
            return;
        }
        if self.monitors.len() < 2 {
            log::info!("Next monitor: there is only one screen");
            return;
        }
        let Some(audience) = self.monitor_of(Role::Audience) else {
            return;
        };
        let next = (audience + 1) % self.monitors.len();
        let presenter = match self.monitor_of(Role::Main) {
            Some(p) if p != next => p,
            _ => audience,
        };
        self.place_windows(next, presenter);
    }

    /// Screens menu: the slides go to monitor `m`. If that is the presenter's screen, the
    /// presenter view moves to where the slides were.
    fn audience_to(&mut self, m: usize) {
        if !self.presenting || self.rehearsal || m >= self.monitors.len() {
            return;
        }
        let audience = self.monitor_of(Role::Audience);
        let presenter = match self.monitor_of(Role::Main) {
            Some(p) if p != m => p,
            _ => audience.unwrap_or(m),
        };
        self.place_windows(m, presenter);
    }

    /// Puts the slides fullscreen on monitor `audience` and the presenter view, maximised,
    /// on monitor `presenter` (windows that are already there stay put). The choice is
    /// remembered for the next start.
    fn place_windows(&mut self, audience: usize, presenter: usize) {
        let (Some(a), Some(p)) = (
            self.monitors.get(audience).cloned(),
            self.monitors.get(presenter).cloned(),
        ) else {
            return;
        };
        let main_on = self.monitor_of(Role::Main);
        let instant = self.instant_fullscreen();
        let Some(g) = self.graphics.as_ref() else {
            return;
        };
        for w in &g.windows {
            match w.role {
                Role::Audience => {
                    fullscreen_on(w.window(), &a, instant);
                    w.window().set_visible(true);
                }
                Role::Main if main_on != Some(presenter) && presenter != audience => {
                    maximise_on(w.window(), &p.info);
                }
                _ => {}
            }
        }
        if let Some(main) = g.main() {
            main.window().focus_window();
        }
        log::info!("Audience on {}, presenter on {}", a.info.name, p.info.name);
        self.audience_choice = Some(a.info.system_name.clone());
        self.remember_beamer(&a.info);
        self.audience_target = Some(a.info);
        self.beamer_lost = false;
        self.beamer_duplicated = false;
    }

    /// Rehearsal: opens or closes the slides in a normal window (what the audience would
    /// see), half the size of the presenter's screen, on that screen.
    fn toggle_slides_window(&mut self, event_loop: &ActiveEventLoop) {
        if !self.presenting || !self.rehearsal {
            return;
        }
        let screen = self.monitor_of(Role::Main);
        let Some(g) = self.graphics.as_mut() else {
            return;
        };
        if g.windows.iter().any(|w| w.role == Role::Audience) {
            g.windows.retain(|w| w.role != Role::Audience);
            log::info!("Slides window closed");
            g.redraw_all();
            return;
        }
        let mut attributes = Window::default_attributes()
            .with_title(format!("Slides (rehearsal) — {APP_NAME}"))
            .with_window_icon(crate::icon::window_icon())
            .with_theme(Some(winit::window::Theme::Dark))
            .with_inner_size(PhysicalSize::new(960, 540));
        if let Some(m) = screen.and_then(|s| self.monitors.get(s)) {
            let (x, y, w, h) = m.info.desktop_rect();
            attributes = attributes
                .with_inner_size(monitors::desktop_size(w / 2.0, h / 2.0))
                .with_position(monitors::desktop_position(x + w / 2.0 - 40.0, y + 60.0));
        }
        match event_loop
            .create_window(attributes)
            .map_err(anyhow::Error::from)
            .and_then(|window| WindowSurface::new(&g.gpu, Arc::new(window)))
        {
            Ok(surface) => {
                style_title_bar(&surface.window);
                let window = AppWindow::new(&g.gpu, Role::Audience, surface);
                window.window().request_redraw();
                g.windows.push(window);
                log::info!("Slides window opened");
            }
            Err(err) => log::error!("Could not open the slides window: {err:#}"),
        }
        g.redraw_all();
    }

    /// Ends the talk: closes the audience window and puts the main window back where the
    /// start screen was.
    fn stop_presentation(&mut self) {
        if !self.presenting {
            return;
        }
        self.presenting = false;
        self.ignore_repeats = self.held_key.clone();
        self.rehearsal = false;
        self.confirm = None;
        self.audience_target = None;
        self.notes_editing = false;
        self.notes_unlocked = false;
        self.notes_edit_target = None;
        if let Some(p) = self.presentation.as_mut() {
            p.save_notes();
        }
        self.beamer_lost = false;
        self.beamer_duplicated = false;
        if let Some(p) = self.presentation.as_mut() {
            p.nav.reset_view();
        }
        self.keys.clear();
        self.cursor_hide_at = None;
        if self.keep_awake.take().is_some() {
            log::info!("Screen may sleep again");
        }
        let geometry = self.start_geometry.take();
        if let Some(g) = self.graphics.as_mut() {
            g.windows.retain(|w| w.role != Role::Audience);
            if let Some(main) = g.windows.iter_mut().find(|w| w.role == Role::Main) {
                main.shown.clear();
                main.slots.clear();
                let window = main.window();
                if let Some(geometry) = geometry {
                    window.set_maximized(false);
                    if let Some(position) = geometry.position {
                        window.set_outer_position(position);
                    }
                    let _ = window.request_inner_size(geometry.size);
                    if geometry.maximized {
                        window.set_maximized(true);
                    }
                }
                window.focus_window();
            }
            g.redraw_all();
        }
        log::info!("Presentation ended");
        self.update_titles();
    }

    /// "Identify screens": a borderless, always-on-top window with a big number in the
    /// middle of each monitor, closed again after `IDENTIFY_TIME`. Clicking again restarts it.
    fn identify_screens(&mut self, event_loop: &ActiveEventLoop) {
        self.close_identify_windows();
        let Some(g) = self.graphics.as_mut() else {
            return;
        };
        for (n, m) in self.monitors.iter().enumerate() {
            let (x, y, mw, mh) = m.info.desktop_rect();
            let side = (mw.min(mh) / 3.0).max(120.0);
            let attributes = Window::default_attributes()
                .with_title(format!("Screen {} — {APP_NAME}", n + 1))
                .with_decorations(false)
                .with_resizable(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_active(false)
                .with_inner_size(monitors::desktop_size(side, side))
                .with_position(monitors::desktop_position(x + (mw - side) / 2.0, y + (mh - side) / 2.0));
            #[cfg(windows)]
            let attributes = {
                use winit::platform::windows::WindowAttributesExtWindows;
                attributes.with_skip_taskbar(true)
            };
            let surface = event_loop
                .create_window(attributes)
                .map_err(anyhow::Error::from)
                .and_then(|window| WindowSurface::new(&g.gpu, Arc::new(window)));
            match surface {
                Ok(surface) => {
                    let window = AppWindow::new(&g.gpu, Role::Identify(n), surface);
                    window.window().request_redraw();
                    g.windows.push(window);
                }
                Err(err) => log::error!("Could not show the number on screen {}: {err:#}", n + 1),
            }
        }
        log::info!("Identify screens: {} numbers shown", self.monitors.len());
        self.identify_until = Some(Instant::now() + IDENTIFY_TIME);
    }

    fn close_identify_windows(&mut self) {
        self.identify_until = None;
        if let Some(g) = self.graphics.as_mut() {
            g.windows.retain(|w| !matches!(w.role, Role::Identify(_)));
        }
    }

    /// Re-reads the monitor list; logs and redraws if it changed (plugged in or out,
    /// resolution or scaling changed, arrangement changed).
    fn refresh_monitors(&mut self) {
        self.monitors_check_at = Instant::now() + MONITOR_POLL;
        let Some(main) = self.graphics.as_ref().and_then(Graphics::main) else {
            return;
        };
        let monitors = monitors::list(main.window());
        let changed = monitors.len() != self.monitors.len()
            || monitors.iter().zip(&self.monitors).any(|(a, b)| a.info != b.info);
        if !changed {
            return;
        }
        let infos: Vec<monitors::MonitorInfo> = monitors.iter().map(|m| m.info.clone()).collect();
        log::info!("Monitors ({}), setup \"{}\":", monitors.len(), monitors::setup_key(&infos));
        for (i, m) in monitors.iter().enumerate() {
            let m = &m.info;
            log::info!(
                "  {}: {} ({}) at {},{} size {}x{} scale {} {}{}{}",
                i + 1,
                m.name,
                m.system_name,
                m.position.0,
                m.position.1,
                m.size.0,
                m.size.1,
                m.scale_factor,
                if m.primary { "primary " } else { "" },
                if m.built_in { "built-in " } else { "" },
                if m.mirrored { "mirrored" } else { "" },
            );
        }
        main.window().request_redraw();
        self.monitors = monitors;
        self.check_beamer();
    }

    /// Unplugging the beamer during a talk: Windows would move the fullscreen slides onto
    /// another screen, usually over the presenter view. Instead they are hidden until that
    /// monitor is back (then they return to it, fullscreen), or until M/S puts them elsewhere.
    fn check_beamer(&mut self) {
        if !self.presenting {
            return;
        }
        let Some(target) = self.audience_target.clone() else {
            return;
        };
        // The system name survives resolution changes; the monitor's own name survives
        // being plugged into another port.
        let Some(g) = self.graphics.as_ref() else {
            return;
        };
        let Some(audience) = g.windows.iter().find(|w| w.role == Role::Audience) else {
            return;
        };
        let infos: Vec<monitors::MonitorInfo> = self.monitors.iter().map(|m| m.info.clone()).collect();
        let presenter = g.main().and_then(|w| monitors::index_of_window(&self.monitors, w.window()));
        let state = monitors::find_beamer(&target, &infos, presenter);
        let instant = self.instant_fullscreen();
        match (state, self.beamer_lost) {
            (monitors::Beamer::Gone | monitors::Beamer::Duplicated, _) => {
                let duplicated = state == monitors::Beamer::Duplicated;
                if self.beamer_lost && self.beamer_duplicated == duplicated {
                    return;
                }
                if duplicated {
                    log::warn!("Audience screen {} duplicated with another screen: slides hidden", target.name);
                } else {
                    log::warn!("Audience screen {} disconnected: slides hidden until it is back", target.name);
                }
                if !self.beamer_lost {
                    leave_fullscreen(audience.window());
                    audience.window().set_visible(false);
                }
                self.beamer_lost = true;
                self.beamer_duplicated = duplicated;
            }
            (monitors::Beamer::Here(i), true) => {
                let m = &self.monitors[i];
                log::info!("Audience screen {} is back", m.info.name);
                fullscreen_on(audience.window(), m, instant);
                audience.window().set_visible(true);
                audience.window().set_cursor_visible(self.settings.hide_cursor_seconds == 0);
                self.cursor_hide_at = None;
                self.beamer_lost = false;
                self.beamer_duplicated = false;
                self.audience_target = Some(m.info.clone());
                if let Some(main) = g.main() {
                    main.window().focus_window();
                }
            }
            _ => return,
        }
        g.redraw_all();
    }

    /// Index of the monitor that gets the slides: the one clicked in the picker if it is
    /// still connected, otherwise the default (plan.md §4).
    fn audience_monitor(&self, infos: &[monitors::MonitorInfo], start_screen: Option<usize>) -> Option<usize> {
        self.audience_choice
            .as_deref()
            .and_then(|name| infos.iter().position(|m| m.system_name == name))
            .or_else(|| {
                let remembered = self.settings.beamer_for(&monitors::setup_key(infos));
                monitors::default_audience(infos, remembered, start_screen)
            })
    }

    /// A dialog is open; navigation keys and shortcuts are ignored meanwhile.
    fn modal_open(&self) -> bool {
        self.error.is_some()
            || self.password_prompt.is_some()
            || self.key_help
            || self.settings_open
            || self.talk_dialog.is_some()
            || self.confirm.is_some()
            || self.notes_conflict()
    }

    /// "The notes file changed" is asked (unsaved edits in the app and a change on disk).
    fn notes_conflict(&self) -> bool {
        self.presentation.as_ref().is_some_and(|p| p.notes_conflict)
    }

    /// Opens the native "Open PDF…" dialog on its own thread; the result comes back as
    /// `AppEvent::FileChosen`. Not on the event loop thread: a modal loop inside a winit
    /// event handler makes winit spin on paint messages (see the step 7 log).
    fn start_open_dialog(&mut self) {
        let Some(main) = self.graphics.as_ref().and_then(Graphics::main) else {
            return;
        };
        if self.open_dialog_running {
            return;
        }
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Open PDF")
            .add_filter("PDF documents", &["pdf"])
            .set_parent(main.window());
        if let Some(dir) = self.presentation.as_ref().and_then(|p| p.path.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.pick_file();
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("open-dialog".into())
            .spawn(move || {
                let path = pollster::block_on(picked).map(|f| f.path().to_path_buf());
                // Fails only if the event loop is already gone.
                let _ = proxy.send_event(AppEvent::FileChosen(path));
            });
        match spawned {
            Ok(_) => self.open_dialog_running = true,
            Err(err) => log::error!("Could not start the file dialog thread: {err}"),
        }
    }

    fn create_main_window(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let attributes = Window::default_attributes()
            .with_title(APP_NAME)
            .with_window_icon(crate::icon::window_icon())
            .with_theme(Some(winit::window::Theme::Dark))
            .with_inner_size(LogicalSize::new(1280.0, 720.0))
            .with_min_inner_size(LogicalSize::new(480.0, 270.0));
        let window = Arc::new(event_loop.create_window(attributes)?);
        style_title_bar(&window);
        // Started from a terminal or another program, Windows may open the window behind
        // whatever has focus; ask for the foreground so the user sees it.
        window.focus_window();

        let (gpu, surface) = Gpu::new(event_loop.owned_display_handle(), window)?;
        let main = AppWindow::new(&gpu, Role::Main, surface);
        self.graphics = Some(Graphics {
            windows: vec![main],
            gpu,
        });
        Ok(())
    }

    /// Brings window `i`'s slots up to date ([`App::fill_slots`]) and the wish list.
    fn update_slide(&mut self, i: usize) {
        let Some(p) = self.presentation.as_ref() else {
            return;
        };
        let audience_page = p.nav.audience_page();
        let slide_part = p.slide_part();
        let presenting = self.presenting;
        let Some(w) = self.graphics.as_mut().and_then(|g| g.windows.get_mut(i)) else {
            return;
        };
        if !w.role.shows_slide(presenting) {
            w.slots.clear();
            w.shown.clear();
            return;
        }
        if w.role == Role::Audience {
            // While frozen, the beamer keeps its page and the presenter browses on.
            let size = w.surface.size();
            w.slots = vec![Slot::new(
                audience_page,
                slide_part,
                false,
                PixelRect {
                    x: 0,
                    y: 0,
                    width: size.width,
                    height: size.height,
                },
            )];
        }
        self.fill_slots(i, None);
        self.update_wanted();
    }

    /// Puts the best page we have into each of window `i`'s slots, without waiting for
    /// PDFium: the exact render from the window's texture cache, else from the page cache
    /// (uploaded), else, if the slot still shows another page, any render of the right page
    /// at another size as a placeholder (scaled, replaced once the sharp one arrives).
    /// While the window is being resized, a slot whose page didn't change keeps its old
    /// texture. `fresh`: the page that just came from the render thread (counts as waited
    /// for, not as a cache hit). Returns whether something changed.
    fn fill_slots(&mut self, i: usize, fresh: Option<RenderRequest>) -> bool {
        let (Some(p), Some(g)) = (self.presentation.as_ref(), self.graphics.as_mut()) else {
            return false;
        };
        let Some(w) = g.windows.get_mut(i) else {
            return false;
        };
        w.shown.resize_with(w.slots.len(), || None);
        let mut changed = false;
        for (k, slot) in w.slots.iter().enumerate() {
            let Some(request) = Self::request_for(p, slot.page, slot.render_area(), slot.part) else {
                continue; // minimised
            };
            let part = slot.part;
            let key = (request, part);
            let shown = w.shown[k].as_ref();
            let up_to_date = shown.is_some_and(|s| s.request == request && s.part == part);
            let page_changed = shown.is_none_or(|s| s.page != slot.page);
            if up_to_date || (w.resize_settles_at.is_some() && !page_changed) {
                continue;
            }

            let (texture, shown_request, source) = if let Some(t) = w.textures.get(&key) {
                (Rc::clone(t), request, Source::Texture)
            } else if let Some(page) = self.pages.get(&request) {
                let t = Rc::new(upload_part(&w.slide_pass, &g.gpu, page, part));
                w.textures.insert(key, Rc::clone(&t), texture_bytes(t.width(), t.height()));
                let source = if fresh == Some(request) { Source::Rendered } else { Source::Memory };
                (t, request, source)
            } else if page_changed {
                // A placeholder: the largest render of this page we have, at any size.
                let same_page = |r: &RenderRequest| r.doc == request.doc && r.page == request.page;
                let texture = w
                    .textures
                    .iter()
                    .filter(|((r, p), _)| same_page(r) && *p == part)
                    .max_by_key(|((r, _), _)| r.width)
                    .map(|((r, _), t)| (*r, Rc::clone(t)));
                let from_memory = || {
                    let (r, page) = self.pages.iter().filter(|(r, _)| same_page(r)).max_by_key(|(r, _)| r.width)?;
                    let t = Rc::new(upload_part(&w.slide_pass, &g.gpu, page, part));
                    Some((*r, t))
                };
                let (r, texture) = match texture {
                    Some(found) => found,
                    None => match from_memory() {
                        Some((r, t)) => {
                            w.textures.insert((r, part), Rc::clone(&t), texture_bytes(t.width(), t.height()));
                            (r, t)
                        }
                        None => continue, // nothing yet: the old page stays until it's rendered
                    },
                };
                (texture, r, Source::Placeholder)
            } else {
                continue; // the placeholder stays until the sharp page arrives
            };
            log::debug!(
                "{:?} slot {k}: page {} at {}x{} {}",
                w.role,
                slot.page + 1,
                texture.width(),
                texture.height(),
                source.describe()
            );
            if page_changed {
                self.stats.count(source);
            }
            w.shown[k] = Some(ShownSlide {
                page: slot.page,
                request: shown_request,
                part,
                texture,
            });
            changed = true;
        }
        w.textures.trim(|_| false);
        changed
    }

    /// The page render needed to show `part` of `page` in `area` (letterboxed, sharp): the
    /// whole page at the size that makes that part fit exactly.
    fn request_for(p: &Presentation, page: u16, area: PixelRect, part: Part) -> Option<RenderRequest> {
        let (page_w, page_h) = p.page_size(page)?;
        let (part_w, part_h) = part.size_of(page_w, page_h);
        let target = letterbox(part_w, part_h, area.width, area.height)?;
        let (width, height) = part.page_pixels(target.width, target.height);
        Some(RenderRequest {
            doc: p.doc,
            page,
            width,
            height,
        })
    }

    /// The quick low-resolution render shown first when nothing of a page is cached.
    fn placeholder_for(p: &Presentation, page: u16, area: PixelRect, part: Part) -> Option<RenderRequest> {
        let small = PixelRect {
            width: (area.width / PLACEHOLDER_SCALE).max(1),
            height: (area.height / PLACEHOLDER_SCALE).max(1),
            ..area
        };
        Self::request_for(p, page, small, part)
    }

    /// Works out every page that should be rendered, most important first, and sends the
    /// render thread what isn't cached yet if that changed (plan.md §3):
    /// 1. a low-resolution placeholder for each shown page of which nothing is cached;
    /// 2. what the windows show now: the beamer's page, then the presenter's current and
    ///    next page (or the start screen's preview);
    /// 3. during a talk, the nearby pages at the size each window would show them: next,
    ///    previous, after next, before previous (`state::nearby_pages`).
    ///
    /// Cached pages on that list are kept when the page cache is trimmed. A window being
    /// resized only asks for pages that changed, as in `fill_slots`.
    fn update_wanted(&mut self) {
        let (Some(p), Some(g)) = (self.presentation.as_ref(), self.graphics.as_ref()) else {
            return;
        };
        let mut list: Vec<RenderRequest> = Vec::new();
        let mut add = |r: Option<RenderRequest>| {
            if let Some(r) = r
                && !list.contains(&r)
            {
                list.push(r);
            }
        };
        let windows = || {
            let audience = g.windows.iter().filter(|w| w.role == Role::Audience);
            let main = g.windows.iter().filter(|w| w.role == Role::Main);
            audience.chain(main).filter(|w| w.role.shows_slide(self.presenting))
        };
        let shown_slots = || {
            windows().flat_map(|w| {
                w.slots.iter().enumerate().filter(move |(k, slot)| {
                    let shown = w.shown.get(*k).and_then(Option::as_ref);
                    let page_changed = shown.is_none_or(|s| s.page != slot.page);
                    w.resize_settles_at.is_none() || page_changed
                })
            })
        };
        let have_any = |page: u16| {
            self.pages.iter().any(|(r, _)| r.page == page)
                || g.windows.iter().any(|w| w.textures.iter().any(|((r, _), _)| r.doc == p.doc && r.page == page))
        };
        for (_, slot) in shown_slots() {
            let sharp = Self::request_for(p, slot.page, slot.render_area(), slot.part);
            if !have_any(slot.page) && sharp.is_some_and(|r| !self.pages.contains(&r)) {
                add(Self::placeholder_for(p, slot.page, slot.area, slot.part));
            }
        }
        for (_, slot) in shown_slots() {
            add(Self::request_for(p, slot.page, slot.render_area(), slot.part));
        }
        if self.presenting {
            let count = p.nav.page_count();
            for page in state::nearby_pages(p.nav.current(), count) {
                for w in windows().filter(|w| w.resize_settles_at.is_none()) {
                    // Each slot at its size: the beamer and the presenter's current slide
                    // (and notes) show the page, the "Next" preview the page after it.
                    for slot in &w.slots {
                        let shows = if slot.next {
                            p.nav.slides().next_preview(page, self.settings.next_preview)
                        } else {
                            Some(page)
                        };
                        if let Some(shows) = shows.filter(|&s| s < count) {
                            add(Self::request_for(p, shows, slot.area, slot.part));
                        }
                    }
                }
            }
        }
        // Prepare mode: the slides before and after the selected one, at the large size.
        if self.preparing
            && let Some(slot) = g.windows.iter().find(|w| w.role == Role::Main).and_then(|w| w.slots.first())
        {
            let count = p.nav.slides().count();
            let near = [self.prepare_slide.checked_add(1), self.prepare_slide.checked_sub(1)];
            for slide in near.into_iter().flatten().filter(|&s| s < count) {
                add(Self::request_for(p, p.slide_page(slide), slot.area, slot.part));
            }
        }
        // Cached pages on the list stay in the cache; the rest may go when it's full.
        self.pages.trim(|r| list.contains(r));
        list.retain(|r| !self.pages.contains(r));
        // What the windows already have (rendered before this list) needn't come again.
        list.retain(|r| !g.windows.iter().any(|w| w.textures.iter().any(|((t, _), _)| t == r)));
        if list != self.wanted {
            log::debug!(
                "Render wish list: {:?}",
                list.iter().map(|r| format!("{}@{}", r.page + 1, r.width)).collect::<Vec<_>>()
            );
            self.renderer.want(list.clone(), self.render_seen);
            self.wanted = list;
        }
    }

    /// A page came back from the render thread: it goes into the page cache, every window
    /// that shows or will soon show it at this size gets it as a texture (so the page
    /// change needs no upload), and shown slots are brought up to date. Pages of another
    /// document are dropped.
    fn page_rendered(&mut self, reply: RenderReply) {
        self.render_seen = self.render_seen.max(reply.seq());
        let (request, page, took) = match reply {
            RenderReply::Rendered { request, page, took, .. } => (request, page, took),
            RenderReply::Failed { request, error, .. } => {
                self.wanted.retain(|r| *r != request);
                log::error!("{error}");
                return;
            }
        };
        self.wanted.retain(|r| *r != request);
        let (Some(p), Some(g)) = (self.presentation.as_ref(), self.graphics.as_mut()) else {
            return;
        };
        if p.doc != request.doc {
            return;
        }
        self.stats.rendered(took);
        log::debug!(
            "Page {} rendered at {}x{} in {:.1} ms",
            request.page + 1,
            request.width,
            request.height,
            took.as_secs_f64() * 1000.0
        );
        // Upload it ahead to every window that would show it at this size (a nearby page
        // in one of its slots), unless that slot already needs it now (fill_slots does it).
        let gpu = &g.gpu;
        for w in &mut g.windows {
            if !w.role.shows_slide(self.presenting) {
                continue;
            }
            let fits = w
                .slots
                .iter()
                .find(|slot| Self::request_for(p, request.page, slot.render_area(), slot.part) == Some(request))
                .map(|slot| slot.part);
            let needed_now = w.slots.iter().any(|slot| slot.page == request.page);
            if let Some(part) = fits
                && !needed_now
                && !w.textures.contains(&(request, part))
            {
                let started = Instant::now();
                let t = upload_part(&w.slide_pass, gpu, &page, part);
                let bytes = texture_bytes(t.width(), t.height());
                w.textures.insert((request, part), Rc::new(t), bytes);
                w.textures.trim(|_| false);
                log::debug!(
                    "{:?}: page {} uploaded ahead in {:.1} ms",
                    w.role,
                    request.page + 1,
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
        }
        self.pages.insert(request, page, texture_bytes(request.width, request.height));
        for i in 0..self.graphics.as_ref().map_or(0, |g| g.windows.len()) {
            if self.fill_slots(i, Some(request))
                && let Some(w) = self.graphics.as_ref().and_then(|g| g.windows.get(i))
            {
                w.window().request_redraw();
            }
        }
        // Trims the page cache (keeping what's wanted) and asks for what's still missing.
        self.update_wanted();
        if self.debug_overlay
            && let Some(main) = self.graphics.as_ref().and_then(Graphics::main)
        {
            main.window().request_redraw();
        }
    }

    /// The render overlay's text: render times, where shown pages came from, cache sizes,
    /// which pages are ready (by size) and how many are still to render.
    fn debug_text(&self) -> Option<String> {
        if !self.debug_overlay {
            return None;
        }
        let p = self.presentation.as_ref()?;
        let s = &self.stats;
        let page = p.nav.current();
        let slides = p.nav.slides();
        let slide = slides.slide_of(page);
        let pages = slides.pages(slide);
        let mut text = format!(
            "Page {}/{}  ·  slide {}/{}, overlay {}/{}  ·  label {}",
            page + 1,
            p.nav.page_count(),
            slide + 1,
            slides.count(),
            page.saturating_sub(pages.start) + 1,
            pages.len(),
            slides.label(page).unwrap_or("–")
        );
        if s.renders > 0 {
            text.push_str(&format!(
                "
render: last {:.0} ms, average {:.0} ms ({} pages)",
                s.last_ms,
                s.total_ms / f64::from(s.renders),
                s.renders
            ));
        }
        text.push_str(&format!(
            "\nshown: {} instant ({} texture, {} memory), {} placeholder, {} waited",
            s.texture + s.memory,
            s.texture,
            s.memory,
            s.placeholder,
            s.waited
        ));
        let mb = |b: usize| b.div_ceil(1 << 20);
        let (tex_n, tex_b) = self.graphics.as_ref().map_or((0, 0), |g| {
            g.windows.iter().fold((0, 0), |(n, b), w| (n + w.textures.len(), b + w.textures.bytes()))
        });
        text.push_str(&format!(
            "\ncache: {} pages, {}/{} MB  ·  textures: {}, {} MB",
            self.pages.len(),
            mb(self.pages.bytes()),
            mb(self.pages.budget()),
            tex_n,
            mb(tex_b)
        ));
        let mut by_size: Vec<((u32, u32), Vec<u16>)> = Vec::new();
        for (r, _) in self.pages.iter() {
            let size = (r.width, r.height);
            match by_size.iter_mut().find(|(s, _)| *s == size) {
                Some((_, pages)) => pages.push(r.page),
                None => by_size.push((size, vec![r.page])),
            }
        }
        by_size.sort_by_key(|(s, _)| std::cmp::Reverse(s.0));
        for ((w, h), pages) in by_size {
            text.push_str(&format!("\n  {w}×{h}: {}", state::page_ranges(&pages)));
        }
        text.push_str(&format!("\nstill to render: {}", self.wanted.len()));
        Some(text)
    }

    /// Opens Prepare mode on the slide of the current page (start screen, or File menu
    /// during a rehearsal, which then ends; notes are locked during a real talk).
    fn open_prepare(&mut self) {
        if self.preparing || self.presentation.is_none() {
            return;
        }
        if self.presenting {
            if !self.rehearsal {
                return;
            }
            self.stop_presentation();
        }
        let Some(p) = self.presentation.as_ref() else {
            return;
        };
        let page = if self.presenting {
            p.nav.current()
        } else {
            self.start_options.start_page.saturating_sub(1)
        };
        self.prepare_slide = p.nav.slides().slide_of(page);
        self.prepare_step = None;
        self.prepare_scroll = true;
        self.preparing = true;
        log::info!("Prepare mode on slide {}", self.prepare_slide + 1);
        if let Some(g) = self.graphics.as_mut() {
            g.clear_slides();
        }
        self.update_titles();
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Back from Prepare mode to the start screen.
    fn close_prepare(&mut self) {
        if !self.preparing {
            return;
        }
        self.preparing = false;
        log::info!("Prepare mode closed");
        if self.prepare_sizes_unsaved {
            self.prepare_sizes_unsaved = false;
            self.save_settings();
        }
        if let Some(p) = self.presentation.as_mut() {
            p.save_notes();
        }
        if let Some(g) = self.graphics.as_mut() {
            g.clear_slides();
        }
        self.update_titles();
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Starts or stops editing the note in the presenter's notes panel (rehearsal, or a
    /// talk after the lock was clicked). Stopping saves.
    fn edit_notes(&mut self, on: bool) {
        if !self.presenting || (on && !self.rehearsal && !self.notes_unlocked) {
            return;
        }
        self.notes_editing = on;
        self.notes_focus = on;
        self.notes_edit_target = None;
        log::info!("Notes panel: editing {}", if on { "on" } else { "off" });
        if !on && let Some(p) = self.presentation.as_mut() {
            p.save_notes();
        }
        if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
            main.window().request_redraw();
        }
    }

    /// The lock on the notes panel during a real talk was clicked: editing is allowed
    /// (the pencil appears) until the talk ends.
    fn unlock_notes(&mut self) {
        if !self.presenting || self.rehearsal {
            return;
        }
        self.notes_unlocked = true;
        log::info!("Notes unlocked for editing during the talk");
        if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
            main.window().request_redraw();
        }
    }

    /// The PDF changed on disk (the watcher, once it settled) or File ▸ Reload (`force`:
    /// even if the bytes are the same): opens the new version in place of the old one and
    /// keeps the place in the talk (hot reload, plan.md, step 46). A file still being
    /// written is tried again a little later; one that can't be opened leaves the old
    /// version in place.
    fn reload_pdf(&mut self, force: bool) {
        let Some(old) = self.presentation.as_mut() else {
            return;
        };
        let path = old.path.clone();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) if crate::render::pdfium::looks_complete(&bytes) => bytes,
            Ok(_) => {
                log::info!("{} is still being written; waiting", path.display());
                self.retry_pdf();
                return;
            }
            Err(err) => {
                log::info!("Can't read {} yet ({err}); waiting", path.display());
                self.retry_pdf();
                return;
            }
        };
        let hash = hash_of(&bytes);
        if hash == old.pdf_hash && !force {
            log::debug!("{} unchanged", path.display());
            return;
        }
        // Edits not saved yet go to the file first: it is re-matched to the new deck below.
        old.save_notes();
        // The titles of the current slide (and of Prepare mode's), read from the old
        // document before it is replaced: they find the slide again when frames moved.
        let part = old.slide_part().fraction();
        let title = |page: u16| {
            self.renderer
                .title(old.doc, page, part)
                .map(|t| sidecar::normalized(&t))
                .filter(|t| !t.is_empty())
        };
        let current_slide = old.nav.slides().slide_of(old.nav.current());
        let current_title = title(old.slide_page(current_slide));
        let prepare_title = self.preparing.then(|| title(old.slide_page(self.prepare_slide))).flatten();
        let password = old.password.clone();
        let mut new = match Presentation::from_bytes(&self.renderer, path.clone(), bytes, password.as_deref()) {
            Ok(new) => new,
            Err(err) => {
                let why = match err {
                    OpenError::PasswordRequired => "it needs another password now".to_owned(),
                    OpenError::Other(err) => err,
                };
                log::warn!("Could not reload {}: {why}; keeping the version shown", path.display());
                if let Some(p) = self.presentation.as_mut() {
                    p.pdf_hash = hash; // not again until the file changes
                }
                return;
            }
        };
        self.pdf_retries = 0;
        let Some(mut old) = self.presentation.take() else {
            return;
        };
        new.notes = self.start_options.notes.resolve(new.detected_notes);
        let slides = new.nav.slides().clone();
        let new_part = new.slide_part().fraction();
        let doc = new.doc;
        let renderer = &self.renderer;
        let same_title = |wanted: &Option<String>, s: u16| {
            wanted.as_ref().is_some_and(|wanted| {
                let last = slides.pages(s).end.saturating_sub(1);
                renderer.title(doc, last, new_part).is_some_and(|t| sidecar::normalized(&t) == *wanted)
            })
        };
        new.nav = old.nav.reloaded(slides.clone(), |s| same_title(&current_title, s));
        if self.preparing {
            let page = old.slide_page(self.prepare_slide);
            let page = old.nav.slides().same_place(page, &slides, |s| same_title(&prepare_title, s));
            self.prepare_slide = slides.slide_of(page);
            self.prepare_delete = None;
        }
        new.watcher = old.watcher.take();
        if old.notes_conflict {
            // The "which version" question stays open with the app's notes.
            new.notes_file = old.notes_file.take();
            new.notes_disk = old.notes_disk.take();
            new.notes_changed = old.notes_changed;
            new.notes_conflict = true;
        } else {
            new.load_notes_file(&self.renderer);
        }
        log::info!(
            "Reloaded {}: {} pages, {} slides; page {} is now page {}",
            path.display(),
            new.nav.page_count(),
            new.nav.slides().count(),
            old.nav.current() + 1,
            new.nav.current() + 1
        );
        let count = new.nav.page_count().max(1);
        self.start_options.start_page = self.start_options.start_page.min(count);
        self.presentation = Some(new);
        // Everything rendered belongs to the old version. The windows keep showing it
        // until the new pages arrive (no blank beamer in between).
        self.pages.clear();
        self.wanted.clear();
        self.stats = RenderStats::default();
        self.notes_edit_target = None;
        if let Some(g) = self.graphics.as_mut() {
            g.windows.iter_mut().for_each(|w| w.textures.clear());
            g.redraw_all();
        }
        self.update_titles();
    }

    /// Looks at the PDF again a little later (still being written), a limited number of
    /// times; the next change on disk starts over.
    fn retry_pdf(&mut self) {
        if self.pdf_retries < PDF_RETRIES {
            self.pdf_retries += 1;
            self.pdf_check_at = Some(Instant::now() + PDF_RETRY);
        } else {
            log::warn!("The PDF stayed incomplete; waiting for the next change");
        }
    }

    /// The watcher saw the notes file change: reload it if it really changed (not our own
    /// save) and nothing is unsaved in the app; with unsaved edits, ask.
    fn check_notes_file(&mut self) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        let text = match sidecar::read_for(&p.path) {
            Ok(Some(text)) => text,
            Ok(None) => {
                if p.notes_disk.take().is_some() {
                    // Kept in the app; the next edit writes the file again.
                    log::info!("Notes file removed outside the app; the notes stay in the app");
                }
                return;
            }
            Err(err) => {
                // E.g. still locked by the program writing it: the next event retries.
                log::warn!("Could not read the changed notes file: {err}");
                return;
            }
        };
        if p.notes_disk.as_deref() == Some(text.as_str()) {
            return; // our own save, or nothing changed
        }
        if p.notes_changed.is_some() {
            log::info!("Notes file changed outside the app while edits are unsaved: asking");
            p.notes_conflict = true;
        } else {
            log::info!("Notes file changed outside the app: reloaded");
            p.use_notes_text(text, &self.renderer);
            self.prepare_delete = None;
        }
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Moves orphaned note `index` to slide `label` (and `step`), after the note it has.
    fn adopt_orphan(&mut self, index: usize, label: &str, step: Option<u16>, title_page: u16) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        let Some(file) = p.notes_file.as_mut() else {
            return;
        };
        let Some(orphan) = file.remove(index) else {
            return;
        };
        let text = match file.note(label, step) {
            Some(existing) => format!("{existing}\n\n{}", orphan.text),
            None => orphan.text,
        };
        log::info!("Orphaned note \"{}\" ({}) moved to slide {label}", orphan.label, orphan.title);
        self.prepare_delete = None;
        self.store_note(label, step, title_page, &text);
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// The answer to "The notes file changed".
    fn resolve_notes_conflict(&mut self, choice: dialogs::NotesConflict) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        p.notes_conflict = false;
        match choice {
            dialogs::NotesConflict::KeepMine => {
                log::info!("Notes conflict: keeping the app's notes");
                p.notes_changed = Some(Instant::now());
                p.save_notes();
            }
            dialogs::NotesConflict::LoadFile => {
                log::info!("Notes conflict: loading the file");
                p.notes_changed = None;
                p.load_notes_file(&self.renderer);
                self.prepare_delete = None;
            }
        }
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Stores an edited note (Prepare mode or the notes panel) and starts the autosave.
    /// The slide's title goes into the heading (to find the slide again after the deck
    /// changed); read from `title_page` once, when the note gets its first text.
    fn store_note(&mut self, label: &str, step: Option<u16>, title_page: u16, text: &str) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        let title = if p.notes_file.as_ref().is_none_or(|f| f.title(label, step).is_empty()) {
            self.renderer.title(p.doc, title_page, p.slide_part().fraction())
        } else {
            None
        };
        let file = p.notes_file.get_or_insert_with(NotesFile::default);
        file.set_note(label, step, text);
        if let Some(title) = title {
            file.set_title(label, step, &title);
        }
        p.notes_changed = Some(Instant::now());
    }

    /// Selects logical slide `slide` in Prepare mode (clamped).
    fn prepare_select(&mut self, slide: i64, scroll: bool) {
        let Some(p) = self.presentation.as_ref() else {
            return;
        };
        let last = i64::from(p.nav.slides().count().saturating_sub(1));
        let slide = slide.clamp(0, last) as u16;
        if slide != self.prepare_slide {
            self.prepare_slide = slide;
            self.prepare_step = None;
            self.prepare_scroll = scroll;
            self.prepare_zoom = prepare::SlideZoom::default();
        }
        if let Some(g) = self.graphics.as_ref() {
            g.redraw_all();
        }
    }

    /// Keys and menu items in Prepare mode: navigation moves between logical slides, Esc /
    /// Ctrl+W go back. Returns `false` for actions handled as usual (quit, open, help).
    fn perform_prepare(&mut self, action: Action) -> bool {
        let slide = i64::from(self.prepare_slide);
        match action {
            Action::NextPage | Action::NextSlide => self.prepare_select(slide + 1, true),
            Action::PreviousPage | Action::PreviousSlide => self.prepare_select(slide - 1, true),
            Action::FirstPage | Action::StartFromBeginning => self.prepare_select(0, true),
            Action::LastPage => self.prepare_select(i64::MAX, true),
            Action::GoTo(page) => {
                if let Some(p) = self.presentation.as_ref() {
                    let target = p.nav.slides().slide_of(page.min(p.nav.page_count() - 1));
                    self.prepare_select(i64::from(target), true);
                }
            }
            Action::ClosePresentation | Action::EditNotes => self.close_prepare(),
            Action::OpenFile | Action::OpenRecent(_) => {
                self.close_prepare();
                return false;
            }
            Action::Quit
            | Action::KeyHelp
            | Action::Settings
            | Action::Reload
            | Action::NotesBigger
            | Action::NotesSmaller
            | Action::DebugOverlay => return false,
            _ => {}
        }
        true
    }

    /// Does what the user asked for, whichever window, key, button or menu it came from.
    fn perform(&mut self, action: Action) {
        if self.preparing && self.perform_prepare(action) {
            return;
        }
        match action {
            Action::NextPage
            | Action::NextSlide
            | Action::PreviousPage
            | Action::PreviousSlide
            | Action::FirstPage
            | Action::LastPage
            | Action::GoTo(_) => self.navigate(action),
            // Screen actions only mean something while the beamer shows the talk.
            Action::Black | Action::White | Action::Freeze if self.presenting => {
                self.navigate(action);
                if let Some(nav) = self.presentation.as_ref().map(|p| &p.nav) {
                    log::info!(
                        "Audience screen: {:?}, frozen on {:?}",
                        nav.cover(),
                        nav.frozen_on().map(|p| p + 1)
                    );
                }
            }
            Action::Black | Action::White | Action::Freeze => {}
            Action::StartFromBeginning => {
                self.navigate(Action::FirstPage);
                if !self.presenting && self.presentation.is_some() {
                    self.start_requested = true;
                }
            }
            Action::Start => self.request_start(),
            Action::OpenFile => self.open_dialog_requested = true,
            Action::OpenRecent(i) => self.open_recent(usize::from(i)),
            Action::ClosePresentation => self.close_presentation(),
            Action::SwapScreens => self.swap_screens(),
            Action::NextMonitor => self.next_monitor(),
            Action::AudienceTo(m) => self.audience_to(usize::from(m)),
            Action::KeyHelp => {
                self.key_help = !self.key_help;
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::Reload => self.reload_pdf(true),
            Action::Settings => {
                self.settings_open = true;
                log::info!("Settings panel opened");
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::ToggleMenuBar if self.presenting => {
                self.settings.menu_bar = !self.settings.menu_bar;
                log::info!("Menu bar {}", if self.settings.menu_bar { "shown" } else { "hidden" });
                self.save_settings();
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::ToggleMenuBar => {}
            Action::TimerStart | Action::TimerPause | Action::TimerReset if self.presenting => {
                let now = Instant::now();
                match action {
                    Action::TimerStart => self.timer.start(now),
                    Action::TimerPause => self.timer.toggle(now),
                    _ => self.timer.reset(),
                }
                log::info!("Timer {:?} at {}", self.timer.state(), state::format_elapsed(self.timer.elapsed(now)));
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::TimerStart | Action::TimerPause | Action::TimerReset => {}
            Action::TalkLength if self.presenting => {
                self.talk_dialog = Some(String::new());
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::TalkLength => {}
            Action::Quit => self.quit(),
            Action::DebugOverlay => {
                self.debug_overlay = !self.debug_overlay;
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::SlidesWindow => self.slides_window_requested = true,
            Action::EditNotes => self.open_prepare(),
            Action::NextPreviewMode => {
                self.settings.next_preview = match self.settings.next_preview {
                    NextPreview::Page => NextPreview::Slide,
                    NextPreview::Slide => NextPreview::Page,
                };
                log::info!("Next preview: {:?}", self.settings.next_preview);
                self.save_settings();
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            Action::NotesBigger | Action::NotesSmaller => {
                let step = if action == Action::NotesBigger { 2.0 } else { -2.0 };
                let range = crate::config::NOTES_FONT_RANGE;
                self.settings.notes_font =
                    (self.settings.notes_font + step).clamp(*range.start(), *range.end());
                log::info!("Notes text size {}", self.settings.notes_font);
                self.save_settings();
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
        }
    }

    /// Applies a navigation or screen action to the open PDF; updates titles and redraws
    /// if something changed.
    fn navigate(&mut self, action: Action) {
        let Some(p) = self.presentation.as_mut() else {
            return;
        };
        let page_before = p.nav.current();
        if p.nav.apply(action) {
            if self.presenting && p.nav.current() != page_before {
                self.timer.page_changed(Instant::now());
            }
            self.update_titles();
            if let Some(g) = self.graphics.as_ref() {
                g.redraw_all();
            }
        }
    }

    /// Draws window `id`: the UI first (if it has one), then the slide, then the UI on top.
    fn redraw(&mut self, id: WindowId) {
        let Some(i) = self.graphics.as_ref().and_then(|g| g.index_of(id)) else {
            return;
        };
        // UI first: a click may change the page shown in this very frame.
        let egui_frame = self.run_ui(i);
        self.update_slide(i);
        let cover = self
            .presentation
            .as_ref()
            .map_or(Cover::None, |p| p.nav.cover());

        let Some(g) = self.graphics.as_mut() else {
            return;
        };
        let gpu = &g.gpu;
        let Some(w) = g.windows.get_mut(i) else {
            return;
        };
        let (background, covered) = match (w.role, cover) {
            (Role::Audience, Cover::Black) => (wgpu::Color::BLACK, true),
            (Role::Audience, Cover::White) => (wgpu::Color::WHITE, true),
            (Role::Main, _) if self.presenting => (PRESENTER_BACKGROUND, false),
            (Role::Main, _) => {
                // Behind the (transparent) start screen; egui's colours are sRGB, the
                // surface wants linear values.
                let c = egui::Rgba::from(start::BACKGROUND);
                (
                    wgpu::Color {
                        r: f64::from(c.r()),
                        g: f64::from(c.g()),
                        b: f64::from(c.b()),
                        a: 1.0,
                    },
                    false,
                )
            }
            _ => (BAR_COLOR, false),
        };
        let slides: Vec<SlideDraw> = if covered {
            Vec::new()
        } else {
            w.slots
                .iter()
                .zip(&w.shown)
                .filter_map(|(slot, shown)| {
                    shown.as_ref().map(|s| SlideDraw {
                        texture: &s.texture,
                        area: slot.area,
                        crop: slot.crop,
                    })
                })
                .collect()
        };
        let (pass, egui) = (&w.slide_pass, &mut w.egui);
        w.surface.draw_frame(gpu, |encoder, views| {
            pass.draw(&gpu.queue, encoder, &views.slide, background, &slides);
            if let (Some(egui), Some(frame)) = (egui.as_mut(), egui_frame) {
                egui.paint(gpu, encoder, &views.ui, frame);
            }
        });
    }

    /// Runs the UI of window `i` (if it has one) and acts on what was clicked.
    fn run_ui(&mut self, i: usize) -> Option<EguiFrame> {
        let monitor_infos: Vec<monitors::MonitorInfo> =
            self.monitors.iter().map(|m| m.info.clone()).collect();
        let start_screen = self
            .graphics
            .as_ref()
            .and_then(|g| g.windows.get(i))
            .and_then(|w| monitors::index_of_window(&self.monitors, w.window()));
        let audience = self.audience_monitor(&monitor_infos, start_screen);
        // Where the windows are now (for the Screens menu).
        let (audience_now, presenter_now) = if self.presenting {
            (self.monitor_of(Role::Audience), self.monitor_of(Role::Main))
        } else {
            (None, None)
        };
        let menu_bar = self.settings.menu_bar;
        let recent = self.settings.recent.clone();
        let key_help = self.key_help;
        let mut settings_draft = self.settings_open.then(|| self.settings.clone());
        let mut settings_action = None;
        let cover_state = self.presentation.as_ref().map_or(Cover::None, |p| p.nav.cover());
        let rehearsal = self.rehearsal;
        let slides_window = self
            .graphics
            .as_ref()
            .is_some_and(|g| g.windows.iter().any(|w| w.role == Role::Audience));
        let confirm = self.confirm;
        let notes_conflict = self.notes_conflict();
        let notes_file_name = self.presentation.as_ref().map_or_else(String::new, |p| {
            sidecar::path_for(&p.path).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        });
        let mut conflict_choice = None;
        let mut confirm_choice = None;
        let debug_overlay = self.debug_overlay;
        let debug_text = self.debug_text();

        let g = self.graphics.as_mut()?;
        let gpu = &g.gpu;
        let w = g.windows.get_mut(i)?;
        let egui = w.egui.as_mut()?;
        if let Role::Identify(n) = w.role {
            let name = self.monitors.get(n).map_or("", |m| m.info.name.as_str());
            return Some(egui.run(gpu, &w.surface.window, |ctx| identify::show(ctx, n + 1, name)));
        }

        let page = self
            .presentation
            .as_ref()
            .map(|p| (p.nav.current(), p.nav.page_count()));
        let frozen_on = self.presentation.as_ref().and_then(|p| p.nav.frozen_on());
        let now = Instant::now();
        let elapsed = self.timer.elapsed(now);
        let talk_length = self.talk_length;
        let (timer_text, urgency) = match talk_length {
            Some(length) => {
                let (text, urgency) = state::countdown(elapsed, length, self.settings.warnings());
                (text, Some(urgency))
            }
            None => (state::format_elapsed(elapsed), None),
        };
        let elapsed_text = state::format_elapsed(elapsed);
        let length_text = talk_length.map(state::format_elapsed).unwrap_or_default();
        let timer_state = self.timer.state();
        let local = chrono::Local::now();
        let clock = local.format("%H:%M").to_string();
        // Repaint when the shown time changes: the next full second of the timer while it
        // runs, otherwise the next minute of the clock.
        let next_tick = if timer_state == TimerState::Running {
            Duration::from_secs(1) - Duration::from_nanos(u64::from(elapsed.subsec_nanos()))
        } else {
            use chrono::Timelike;
            Duration::from_secs(u64::from(60 - local.second().min(59)))
        };
        // Height / width of the next page, for its preview (None on the last page).
        let current_aspect = self
            .presentation
            .as_ref()
            .and_then(|p| p.slide_aspect(p.nav.current()));
        let notes_aspect = self
            .presentation
            .as_ref()
            .and_then(|p| p.notes_aspect(p.nav.current()));
        let note = self
            .presentation
            .as_ref()
            .and_then(|p| p.note(p.nav.current()).map(str::to_owned));
        let no_notes = self
            .presentation
            .as_ref()
            .map_or_else(String::new, Presentation::no_notes_text);
        // The notes panel: locked in a real talk until clicked; while editing, which note.
        let notes_edit = if self.notes_editing {
            NotesEdit::On {
                focus: std::mem::take(&mut self.notes_focus),
            }
        } else if self.rehearsal || self.notes_unlocked {
            NotesEdit::Off
        } else {
            NotesEdit::Locked
        };
        let mut edit_target = self
            .presentation
            .as_ref()
            .filter(|_| self.presenting && self.notes_editing)
            .map(|p| {
                let current = p.nav.current();
                let label = p.note_label(current);
                // A step with its own note edits that; else the slide's note.
                let step = match self.notes_edit_target {
                    Some((page, step)) if page == current => step,
                    _ => {
                        let step = p.step_of(current);
                        p.notes_file
                            .as_ref()
                            .is_some_and(|f| f.note(&label, Some(step)).is_some())
                            .then_some(step)
                    }
                };
                let text = p.notes_file.as_ref().and_then(|f| f.note(&label, step)).unwrap_or("").to_owned();
                EditTarget {
                    page: current,
                    title_page: if step.is_some() { current } else { p.slide_page(p.nav.slides().slide_of(current)) },
                    label,
                    step,
                    text,
                }
            });
        self.notes_edit_target = edit_target.as_ref().map(|t| (t.page, t.step));
        let mut edit_text = edit_target.as_mut().map(|t| std::mem::take(&mut t.text)).unwrap_or_default();
        let mut edit_changed = false;
        let notes_font = self.settings.notes_font;
        // Prepare mode: the selected slide, its label, note and page, and which slides
        // have notes.
        let preparing = self.preparing && self.presentation.is_some();
        let prepare_slide = self.prepare_slide;
        let prepare_scroll = std::mem::take(&mut self.prepare_scroll);
        let prepare_focus = std::mem::take(&mut self.prepare_focus);
        let prepare_step = self.prepare_step;
        let (prepare_info, mut prepare_text) = match self.presentation.as_ref() {
            Some(p) if preparing => {
                let slides = p.nav.slides();
                let count = slides.count();
                let pages = slides.pages(prepare_slide);
                let steps = pages.end.saturating_sub(pages.start);
                // A step past the slide's end (can't happen through the UI) edits the slide.
                let step = prepare_step.filter(|&s| s <= steps);
                let page = step.map_or_else(|| p.slide_page(prepare_slide), |s| pages.start + s - 1);
                let label = p.note_label(pages.start);
                let file = p.notes_file.as_ref();
                let has_note = (0..count).map(|s| file.is_some_and(|f| f.has_any(&p.note_label(slides.pages(s).start))));
                let step_has_note = (0..=steps)
                    .map(|s| file.is_some_and(|f| f.note(&label, (s > 0).then_some(s)).is_some()))
                    .collect();
                let text = file.and_then(|f| f.note(&label, step)).unwrap_or("").to_owned();
                let orphans = file.map_or_else(Vec::new, |f| {
                    f.orphans(&p.slide_labels())
                        .into_iter()
                        .map(|index| {
                            let n = &f.notes()[index];
                            let step = n.step.map_or_else(String::new, |s| format!(", step {s}"));
                            let title = if n.title.is_empty() { String::new() } else { format!(" · {}", n.title) };
                            prepare::Orphan {
                                index,
                                heading: format!("Slide {}{step}{title}", n.label),
                                text: n.text.clone(),
                            }
                        })
                        .collect()
                });
                let info = PrepareInfo {
                    orphans,
                    file_name: p.file_name(),
                    count,
                    aspect: p.slide_aspect(page).unwrap_or(9.0 / 16.0),
                    has_note: has_note.collect(),
                    status: p.notes_status(),
                    steps,
                    step,
                    step_has_note,
                    page,
                    label,
                };
                (Some(info), text)
            }
            _ => (None, String::new()),
        };
        let mut prepare_action = None;
        let mut prepare_layout: Option<prepare::Layout> = None;
        let mut pointer_down = false;
        let mut prepare_changed = false;
        let next_preview = self.settings.next_preview;
        let next_page = self
            .presentation
            .as_ref()
            .and_then(|p| p.nav.slides().next_preview(p.nav.current(), next_preview));
        let slide_counter = self.presentation.as_ref().and_then(|p| {
            let slides = p.nav.slides();
            slides.has_overlays().then(|| slides.position(p.nav.current()).text())
        });
        let next_aspect = self.presentation.as_ref().and_then(|p| {
            p.slide_aspect(next_page?)
        });
        let presenting = self.presenting;
        let beamer_lost = self.beamer_lost.then_some(self.beamer_duplicated);
        let cover = self.presentation.as_ref().and_then(|p| p.nav.cover().label());
        let jump = self.keys.pending_digits().map(str::to_owned);
        let mut start_options = self.start_options;
        let start_page = start_options
            .start_page
            .saturating_sub(1)
            .min(page.map_or(0, |(_, n)| n.saturating_sub(1)));
        let loaded = self.presentation.as_ref().map(|p| Loaded {
            path: p.path.to_string_lossy().into_owned(),
            file_name: file_name(&p.path),
            page_count: p.nav.page_count(),
            slide_count: p.nav.slides().count(),
            detected_notes: p.detected_notes,
            notes_file: p.notes_file.as_ref().map(|f| f.count_on(&p.slide_labels())),
            aspect: p.page_size(start_page)
                .and_then(|(w, h)| (w > 0.0).then(|| h / w)),
        });
        let recent_files = self.settings.recent.clone();
        let mut talk_dialog = self.talk_dialog.take();
        let current_seconds = self.start_options.talk_seconds;
        let mut talk_dialog_result = None;
        let mut preview: Option<egui::Rect> = None;
        let file_hovering = self.file_hovering;
        let screens = Screens {
            monitors: &monitor_infos,
            audience,
            presenter: monitors::presenter_screen(&monitor_infos, audience, start_screen),
        };
        let error = self.error.as_ref();
        let mut prompt = self.password_prompt.as_mut();
        let (mut nav, mut start_action, mut error_dismissed, mut password_action) =
            (None, None, false, None);
        let mut key_help_closed = false;
        let mut layout: Option<presenter::Layout> = None;
        let mut next_share = None;
        let egui_frame = egui.run(gpu, &w.surface.window, |ctx| {
            if presenting {
                if let Some((current, count)) = page {
                    let (clicked, areas) = presenter::show(
                        ctx,
                        &presenter::View {
                            current,
                            count,
                            slide_counter: slide_counter.as_deref(),
                            next_is_slide: next_preview == NextPreview::Slide,
                            notes_aspect,
                            note: note.as_deref(),
                            no_notes: &no_notes,
                            notes_font,
                            notes_edit,
                            note_key: edit_target.as_ref().map_or(("", None), |t| (t.label.as_str(), t.step)),
                            current_aspect,
                            next_aspect,
                            cover,
                            frozen_on,
                            jump: jump.as_deref(),
                            timer: &timer_text,
                            timer_state,
                            talk: urgency.map(|urgency: Urgency| presenter::Talk {
                                urgency,
                                elapsed: &elapsed_text,
                                length: &length_text,
                            }),
                            clock: &clock,
                            menu: menu_bar.then_some(MenuView {
                                current,
                                count,
                                cover: cover_state,
                                frozen: frozen_on.is_some(),
                                timer_state,
                                monitors: &monitor_infos,
                                audience: audience_now,
                                presenter: presenter_now,
                                recent: &recent,
                                rehearsal,
                                slides_window,
                                debug: debug_overlay,
                                next_is_slide: next_preview == NextPreview::Slide,
                            }),
                            rehearsal,
                            next_share: self.settings.presenter_next_share,
                        },
                        &mut edit_text,
                    );
                    ctx.request_repaint_after(next_tick);
                    nav = clicked;
                    edit_changed = areas.note_changed;
                    layout = Some(areas);
                    pointer_down = ctx.input(|i| i.pointer.any_down());
                }
                if let Some(text) = debug_text.as_deref() {
                    presenter::debug_overlay(ctx, text);
                }
                match beamer_lost {
                    Some(false) => presenter::notice(
                        ctx,
                        "Beamer disconnected. The slides come back when it is plugged in again \
                         (or press M to show them on another screen).",
                    ),
                    Some(true) => presenter::notice(
                        ctx,
                        "Windows shows the same picture on the beamer as here (\"Duplicate\"). \
                         Press Win+P and choose \"Extend\": the slides go back to the beamer.",
                    ),
                    None => {}
                }
            } else if let Some(info) = prepare_info.as_ref() {
                let (a, l, changed) = prepare::show(
                    ctx,
                    &prepare::View {
                        file_name: &info.file_name,
                        slide: prepare_slide,
                        count: info.count,
                        label: &info.label,
                        aspect: info.aspect,
                        scroll_to_selected: prepare_scroll,
                        has_note: &info.has_note,
                        notes_font,
                        focus_note: prepare_focus,
                        save_status: &info.status.0,
                        save_failed: info.status.1,
                        formatted: self.prepare_formatted,
                        steps: info.steps,
                        step: info.step,
                        step_has_note: &info.step_has_note,
                        orphans: &info.orphans,
                        orphans_open: self.prepare_orphans,
                        confirm_delete: self.prepare_delete,
                        zoom: self.prepare_zoom,
                        split: self.settings.prepare_split,
                        list_width: self.settings.prepare_list_width,
                    },
                    &mut prepare_text,
                );
                prepare_action = a;
                prepare_layout = Some(l);
                pointer_down = ctx.input(|i| i.pointer.any_down());
                prepare_changed = changed;
            } else {
                let (a, rect) = start::show(
                    ctx,
                    &start::View {
                        file_hovering,
                        screens: &screens,
                        loaded: loaded.as_ref(),
                        recent: &recent_files,
                    },
                    &mut start_options,
                );
                start_action = a;
                preview = rect;
            }
            if let Some(e) = error {
                error_dismissed = dialogs::error(ctx, &e.title, &e.message);
            } else if let Some(prompt) = prompt.as_deref_mut() {
                password_action = dialogs::password(
                    ctx,
                    &file_name(&prompt.path),
                    &mut prompt.input,
                    prompt.wrong,
                );
            } else if key_help {
                key_help_closed = dialogs::key_help(ctx);
            } else if let Some(draft) = settings_draft.as_mut() {
                settings_action = settings::show(ctx, draft);
            } else if let Some(text) = talk_dialog.as_mut() {
                talk_dialog_result = dialogs::talk_length(ctx, text, current_seconds);
            } else if notes_conflict {
                conflict_choice = dialogs::notes_conflict(ctx, &notes_file_name);
            } else if let Some(what) = confirm {
                confirm_choice = dialogs::confirm(ctx, what, rehearsal, &elapsed_text);
            }
        });
        w.egui_repaint_at = (egui_frame.repaint_after < Duration::from_secs(3600))
            .then(|| Instant::now() + egui_frame.repaint_after);
        // The presenter view decides where the current and next slide go.
        w.slots.clear();
        if let (Some(layout), Some((current, _))) = (layout, page) {
            next_share = Some(layout.next_share);
            let ppp = egui_frame.pixels_per_point();
            let size = w.surface.size();
            let size = (size.width, size.height);
            let slide = self.presentation.as_ref().map_or(Part::Whole, Presentation::slide_part);
            let notes = self
                .presentation
                .as_ref()
                .and_then(|p| p.notes)
                .map_or(Part::Whole, NotesSide::notes_part);
            let pages = [
                (Some(current), Some(layout.current), slide, false),
                (next_page, layout.next, slide, true),
                (Some(current), layout.notes, notes, false),
            ];
            for (page, rect, part, next) in pages {
                if let (Some(page), Some(rect)) = (page, rect)
                    && let Some(area) = presenter::to_pixels(rect, ppp, size)
                {
                    w.slots.push(Slot::new(page, part, next, area));
                }
            }
        }
        // Prepare mode: the selected slide large, and the visible thumbnails.
        if let (Some(l), Some(p)) = (prepare_layout.as_ref(), self.presentation.as_ref()) {
            let ppp = egui_frame.pixels_per_point();
            let size = w.surface.size();
            let size = (size.width, size.height);
            let part = p.slide_part();
            let large = prepare_info.as_ref().map_or(0, |i| i.page);
            let thumbs = l.thumbs.iter().map(|&(slide, rect)| (p.slide_page(slide), rect));
            for (k, (page, rect)) in std::iter::once((large, l.slide)).chain(thumbs).enumerate() {
                if let Some(area) = presenter::to_pixels(rect, ppp, size) {
                    let mut slot = Slot::new(page, part, false, area);
                    if k == 0 && l.zoom.is_zoomed() {
                        // The large slide under the magnifier.
                        let (x, y, s) = l.zoom.crop();
                        slot.crop = Crop { x, y, width: s, height: s };
                        slot.zoom = l.zoom.factor;
                    }
                    w.slots.push(slot);
                }
            }
        }
        // The start screen's preview of the start page.
        if let (Some(rect), true) = (preview, self.presentation.is_some()) {
            let size = w.surface.size();
            if let Some(area) =
                presenter::to_pixels(rect, egui_frame.pixels_per_point(), (size.width, size.height))
            {
                // The start screen shows the whole page (with notes, if any).
                w.slots.push(Slot::new(start_page, Part::Whole, false, area));
            }
        }
        let window = w.surface.window.clone();

        if start_options.notes != self.start_options.notes
            && let Some(p) = self.presentation.as_mut()
        {
            p.notes = start_options.notes.resolve(p.detected_notes);
            log::info!("Notes layout: {:?} → {:?}", start_options.notes, p.notes);
            self.start_options = start_options;
            self.store_start_options();
            window.request_redraw();
        }
        self.start_options = start_options;
        self.talk_dialog = talk_dialog;
        if let Some(l) = prepare_layout.as_ref() {
            if l.zoom != self.prepare_zoom {
                self.prepare_zoom = l.zoom;
                window.request_redraw();
            }
            // Dragged sizes are used at once and saved once the mouse button is up.
            let moved = (l.split - self.settings.prepare_split).abs() > 0.001
                || (l.list_width - self.settings.prepare_list_width).abs() > 0.5;
            if moved {
                self.settings.prepare_split = l.split;
                self.settings.prepare_list_width = l.list_width;
                self.prepare_sizes_unsaved = true;
                window.request_redraw();
            }
            if self.prepare_sizes_unsaved && !pointer_down {
                self.prepare_sizes_unsaved = false;
                log::info!(
                    "Prepare mode sizes: slide {:.0} % of the height, list {:.0} pt",
                    self.settings.prepare_split * 100.0,
                    self.settings.prepare_list_width
                );
                self.save_settings();
            }
        }
        if let Some(share) = next_share {
            // As in Prepare mode: used at once, saved once the mouse button is up.
            if (share - self.settings.presenter_next_share).abs() > 0.001 {
                self.settings.presenter_next_share = share;
                self.presenter_sizes_unsaved = true;
                window.request_redraw();
            }
            if self.presenter_sizes_unsaved && !pointer_down {
                self.presenter_sizes_unsaved = false;
                log::info!("Next preview: at most {:.0} % of the side panel", share * 100.0);
                self.save_settings();
            }
        }
        if prepare_changed && let Some(info) = prepare_info.as_ref() {
            self.store_note(&info.label, info.step, info.page, &prepare_text);
        }
        if edit_changed && let Some(target) = edit_target.as_ref() {
            self.store_note(&target.label, target.step, target.title_page, &edit_text);
        }
        match prepare_action {
            Some(PrepareAction::Select(slide)) => self.prepare_select(i64::from(slide), false),
            Some(PrepareAction::Done) => self.close_prepare(),
            Some(PrepareAction::Step(step)) => {
                self.prepare_step = step;
                self.prepare_focus = !self.prepare_formatted;
                if let Some(g) = self.graphics.as_ref() {
                    g.redraw_all();
                }
            }
            Some(PrepareAction::Orphans(on)) => {
                self.prepare_orphans = on;
                self.prepare_delete = None;
                if let Some(g) = self.graphics.as_ref() {
                    g.redraw_all();
                }
            }
            Some(PrepareAction::Adopt(index)) => {
                if let Some(info) = prepare_info.as_ref() {
                    self.adopt_orphan(index, &info.label, info.step, info.page);
                }
            }
            Some(PrepareAction::AskDelete(index)) => {
                self.prepare_delete = Some(index);
                if let Some(g) = self.graphics.as_ref() {
                    g.redraw_all();
                }
            }
            Some(PrepareAction::Delete(index)) => {
                self.prepare_delete = None;
                if let Some(index) = index
                    && let Some(p) = self.presentation.as_mut()
                    && let Some(note) = p.notes_file.as_mut().and_then(|f| f.remove(index))
                {
                    log::info!("Orphaned note \"{}\" ({}) deleted", note.label, note.title);
                    p.notes_changed = Some(Instant::now());
                }
                if let Some(g) = self.graphics.as_ref() {
                    g.redraw_all();
                }
            }
            Some(PrepareAction::Formatted(on)) => {
                self.prepare_formatted = on;
                // Back to editing: the cursor goes into the text field.
                self.prepare_focus = !on;
                if let Some(g) = self.graphics.as_ref() {
                    g.redraw_all();
                }
            }
            None => {}
        }
        match talk_dialog_result {
            Some(true) => {
                // Nothing typed, or nothing readable: the length stays as it was.
                let seconds = self
                    .talk_dialog
                    .take()
                    .filter(|t| !t.trim().is_empty())
                    .and_then(|t| state::parse_talk_length(&t))
                    .unwrap_or(self.start_options.talk_seconds);
                self.start_options.talk_seconds = seconds;
                self.talk_length = (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)));
                log::info!("Talk length set to {}", state::format_talk_length(seconds));
                self.store_start_options();
                window.request_redraw();
            }
            Some(false) => {
                self.talk_dialog = None;
                window.request_redraw();
            }
            None => {}
        }

        if let Some(choice) = conflict_choice {
            self.resolve_notes_conflict(choice);
        }
        if let Some(choice) = confirm_choice {
            self.resolve_confirm(choice);
        }
        if error_dismissed {
            self.error = None;
            window.request_redraw();
        }
        if key_help_closed {
            self.key_help = false;
            window.request_redraw();
        }
        if let Some(draft) = settings_draft {
            self.apply_settings(draft);
        }
        match settings_action {
            Some(settings::SettingsAction::Close) => {
                self.settings_open = false;
                log::info!(
                    "Settings panel closed: notes {} pt, next preview {:?}, new PDFs' notes {:?}, \
                     countdown yellow {} / red {} min, pointer hides after {} s",
                    self.settings.notes_font,
                    self.settings.next_preview,
                    self.settings.default_notes,
                    self.settings.warn_soon_minutes,
                    self.settings.warn_last_minutes,
                    self.settings.hide_cursor_seconds
                );
                self.save_settings();
                window.request_redraw();
            }
            Some(settings::SettingsAction::KeyHelp) => {
                self.key_help = true;
                window.request_redraw();
            }
            None => {}
        }
        match password_action {
            Some(dialogs::PasswordAction::Submit) => {
                if let Some(prompt) = self.password_prompt.take() {
                    self.try_open(prompt.path, Some(&prompt.input));
                }
                // A wrong password reopens the prompt; draw it right away.
                window.request_redraw();
            }
            Some(dialogs::PasswordAction::Cancel) => {
                self.password_prompt = None;
                window.request_redraw();
            }
            None => {}
        }
        match start_action {
            Some(StartAction::OpenDialog) => self.open_dialog_requested = true,
            Some(StartAction::IdentifyScreens) => self.identify_requested = true,
            Some(StartAction::StartPresentation) => self.request_start(),
            Some(StartAction::OpenRecent(k)) => self.open_recent(k),
            Some(StartAction::RemoveRecent(k)) => {
                if k < self.settings.recent.len() {
                    let path = self.settings.recent[k].clone();
                    self.settings.remove_recent(&path);
                    self.save_settings();
                }
                window.request_redraw();
            }
            Some(StartAction::CloseFile) => self.close_presentation(),
            Some(StartAction::EditNotes) => self.open_prepare(),
            Some(StartAction::Settings) => self.perform(Action::Settings),
            Some(StartAction::ChooseAudience(m)) => {
                if let Some(m) = monitor_infos.get(m) {
                    log::info!("Audience screen chosen: {} ({})", m.name, m.system_name);
                    self.audience_choice = Some(m.system_name.clone());
                    self.remember_beamer(m);
                }
                window.request_redraw();
            }
            None => {}
        }
        let action = match nav {
            Some(Nav::Previous) => Some(Action::PreviousPage),
            Some(Nav::Next) => Some(Action::NextPage),
            Some(Nav::Close) => Some(Action::ClosePresentation),
            Some(Nav::Timer) => Some(Action::TimerPause),
            Some(Nav::GoTo(page)) => Some(Action::GoTo(page)),
            Some(Nav::Do(action)) => Some(action),
            Some(Nav::EditNotes(on)) => {
                self.edit_notes(on);
                None
            }
            Some(Nav::UnlockNotes) => {
                self.unlock_notes();
                None
            }
            None => None,
        };
        if let Some(action) = action {
            self.perform(action);
        }
        Some(egui_frame)
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Only redraw when something changes (no busy loop).
        event_loop.set_control_flow(ControlFlow::Wait);

        if self.graphics.is_some() {
            return;
        }
        if let Err(err) = self.create_main_window(event_loop) {
            // Shown by `main` after the loop ends (a native dialog here would hang, see above).
            self.fatal = Some(format!("{err:#}"));
            event_loop.exit();
            return;
        }
        self.refresh_monitors();
        // Without PDFium nothing can be shown: say so at once, with what to do.
        if let Err(err) = self.renderer.check() {
            log::error!("{err}");
            self.error = Some(ErrorNotice {
                title: "PDFium is missing".to_owned(),
                message: err,
            });
            self.initial_pdf = None;
        }
        // Without a PDF (or if it can't be opened) the start screen is shown.
        if let Some(path) = self.initial_pdf.take() {
            self.open_pdf(path);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(g) = self.graphics.as_mut() else {
            return;
        };
        let Some(i) = g.index_of(id) else {
            return;
        };
        let w = &mut g.windows[i];
        let role = w.role;
        let egui_has_focus = w.egui.as_ref().is_some_and(EguiLayer::has_focused_widget);
        let egui_popup_open = w.egui.as_ref().is_some_and(EguiLayer::popup_open);
        // Not RedrawRequested: egui-winit answers it with "repaint", which would request
        // another redraw and redraw forever (60 fps while idle).
        let egui_consumed = !matches!(event, WindowEvent::RedrawRequested)
            && match w.egui.as_mut() {
                Some(egui) => egui.on_window_event(&w.surface.window, &event),
                None => false,
            };
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    ref logical_key,
                    state: ElementState::Pressed,
                    repeat: false,
                    ..
                },
            is_synthetic: false,
            ..
        } = event
        {
            self.held_key = Some(logical_key.clone());
        }

        match event {
            // When a window gets the focus, winit replays every key that is physically held
            // as a synthetic press (and on losing it, a synthetic release). They are not new
            // key presses: starting a talk with Enter moves the focus to the beamer window and
            // back, and each replayed Enter would turn a page.
            WindowEvent::KeyboardInput {
                event: ref e,
                is_synthetic: true,
                ..
            } => log::info!("Ignored replayed key {:?} {:?} (focus change)", e.logical_key, e.state),
            WindowEvent::CloseRequested => match role {
                Role::Main if self.presenting => self.ask(Confirm::Quit),
                Role::Main => event_loop.exit(),
                // The rehearsal's slides window just closes.
                Role::Audience if self.rehearsal => {
                    g.windows.remove(i);
                    g.redraw_all();
                    log::info!("Slides window closed");
                }
                // Alt+F4 on the beamer window asks to end the talk.
                Role::Audience => self.ask(Confirm::EndTalk),
                Role::Identify(_) => {
                    g.windows.remove(i);
                }
            },
            WindowEvent::Resized(size) => {
                let gpu = &g.gpu;
                let w = &mut g.windows[i];
                w.surface.resize(gpu, size);
                w.resize_settles_at = Some(Instant::now() + RESIZE_DEBOUNCE);
                w.window().request_redraw();
            }
            WindowEvent::HoveredFile(_) => {
                self.file_hovering = true;
                g.redraw_all();
            }
            WindowEvent::HoveredFileCancelled => {
                self.file_hovering = false;
                g.redraw_all();
            }
            // Several files dropped at once arrive as several events; the last one wins.
            WindowEvent::DroppedFile(path) => {
                self.file_hovering = false;
                self.open_pdf(path);
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // A `Resized` event with the new physical size follows.
                log::info!("Scale factor changed to {scale_factor}");
                self.refresh_monitors();
            }
            // Cheap moments to notice monitor changes (besides polling in `about_to_wait`).
            // Windows moves the slides away when their monitor disappears: check now
            // rather than at the next poll.
            WindowEvent::Moved(_) if role == Role::Audience => self.refresh_monitors(),
            WindowEvent::Moved(_) | WindowEvent::Focused(true) if role == Role::Main => {
                self.refresh_monitors();
                // Moving to another monitor can change the default roles in the picker.
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            // While "End the talk?" / "Quit?" is open, keys answer it.
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        repeat,
                        ..
                    },
                ..
            } if self.confirm.is_some() => self.confirm_key(&logical_key, repeat),
            // F1 again closes the key bindings (other keys are blocked while it is open).
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::F1),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } if self.key_help => self.perform(Action::KeyHelp),
            // Releasing the key that started / ended the talk ends the time its repeats are
            // ignored. (Only that key: on a German layout opening the beamer window produces
            // an AltGr press and release of its own.)
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Released,
                        ..
                    },
                ..
            } => {
                if self.held_key.as_ref() == Some(&logical_key) {
                    self.held_key = None;
                }
                if self.ignore_repeats.as_ref() == Some(&logical_key) {
                    self.ignore_repeats = None;
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        ref logical_key,
                        repeat: true,
                        ..
                    },
                ..
            } if self.ignore_repeats.as_ref() == Some(logical_key) => {}
            // While typing a note, Page Up / Down (a clicker) still change the slide in
            // Prepare mode and the page in the presenter's notes panel; other keys type.
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(key @ (NamedKey::PageUp | NamedKey::PageDown)),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } if (self.preparing || (self.presenting && self.notes_editing))
                && egui_consumed
                && !self.modal_open() =>
            {
                let next = key == NamedKey::PageDown;
                if self.preparing {
                    self.prepare_focus = egui_has_focus;
                    self.perform(if next { Action::NextSlide } else { Action::PreviousSlide });
                } else {
                    self.notes_focus = egui_has_focus;
                    self.perform(if next { Action::NextPage } else { Action::PreviousPage });
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } if !egui_consumed && !self.modal_open() => {
                // Enter and Space on a focused button belong to that button, Esc on an open
                // menu closes the menu. (A clicker's keys still turn pages with a menu open.)
                let for_button = (egui_has_focus
                    && matches!(logical_key, Key::Named(NamedKey::Enter | NamedKey::Space)))
                    || (egui_popup_open && matches!(logical_key, Key::Named(NamedKey::Escape)));
                if !for_button
                    && let Some(action) = self.keys.key(
                        &logical_key,
                        self.modifiers.state(),
                        self.presenting || self.preparing,
                    )
                {
                    self.perform(action);
                }
                // A typed page number shows in the presenter's page bar.
                if let Some(main) = self.graphics.as_ref().and_then(Graphics::main) {
                    main.window().request_redraw();
                }
            }
            // Moving the mouse over the beamer shows the pointer for a moment.
            WindowEvent::CursorMoved { .. } if role == Role::Audience && !self.rehearsal => {
                if self.cursor_hide_at.is_none()
                    && let Some(w) = self.graphics.as_ref().and_then(|g| g.windows.get(i))
                {
                    w.window().set_cursor_visible(true);
                }
                self.cursor_hide_at = self.settings.hide_cursor_after().map(|d| Instant::now() + d);
            }
            // Left click on the beamer = next page (plan.md §8). In the presenter window egui
            // handles every click itself (the current slide answers with `Nav::Next`): egui
            // doesn't report clicks on its panels as consumed, so handling them here as well
            // would turn the page on every button click.
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if role == Role::Audience && self.presenting && !self.modal_open() => {
                self.perform(Action::NextPage);
            }
            WindowEvent::RedrawRequested => self.redraw(id),
            _ => {}
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::FileChosen(path) => {
                self.open_dialog_running = false;
                if let Some(path) = path {
                    self.open_pdf(path);
                }
            }
            AppEvent::Rendered(reply) => self.page_rendered(reply),
            // Editors and syncs write in several steps: look once things settled.
            AppEvent::NotesFileChanged => self.notes_check_at = Some(Instant::now() + NOTES_SETTLE),
            AppEvent::PdfChanged => {
                self.pdf_check_at = Some(Instant::now() + PDF_SETTLE);
                self.pdf_retries = 0;
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if std::mem::take(&mut self.open_dialog_requested) {
            self.start_open_dialog();
        }

        if std::mem::take(&mut self.quit_requested) {
            event_loop.exit();
            return;
        }
        if std::mem::take(&mut self.start_requested) {
            self.start_presentation(event_loop);
        }
        if std::mem::take(&mut self.slides_window_requested) {
            self.toggle_slides_window(event_loop);
        }
        if std::mem::take(&mut self.identify_requested) {
            self.identify_screens(event_loop);
        }

        let now = Instant::now();
        if self.identify_until.is_some_and(|at| now >= at) {
            self.close_identify_windows();
        }
        if self.cursor_hide_at.is_some_and(|at| now >= at) {
            self.cursor_hide_at = None;
            if let Some(g) = self.graphics.as_ref() {
                for w in g.windows.iter().filter(|w| w.role == Role::Audience) {
                    w.window().set_cursor_visible(false);
                }
            }
        }
        if now >= self.monitors_check_at {
            self.refresh_monitors();
        }
        if self.notes_check_at.is_some_and(|at| now >= at) {
            self.notes_check_at = None;
            self.check_notes_file();
        }
        if self.pdf_check_at.is_some_and(|at| now >= at) {
            self.pdf_check_at = None;
            self.reload_pdf(false);
        }
        // Autosave: typing stopped for a moment (not while asking which version to keep).
        if let Some(p) = self.presentation.as_mut()
            && !p.notes_conflict
            && p.notes_changed.is_some_and(|at| now >= at + NOTES_SAVE_DELAY)
        {
            p.save_notes();
            if let Some(g) = self.graphics.as_ref() {
                g.redraw_all();
            }
        }
        let save_at = self
            .presentation
            .as_ref()
            .filter(|p| !p.notes_conflict)
            .and_then(|p| p.notes_changed)
            .map(|at| at + NOTES_SAVE_DELAY);
        // Hotplug polling (plan.md §4): winit has no event for plugged-in screens.
        let mut next: Option<Instant> = Some(self.monitors_check_at);
        for at in [self.identify_until, self.cursor_hide_at, save_at, self.notes_check_at, self.pdf_check_at]
            .into_iter()
            .flatten()
        {
            next = next.map(|n| n.min(at));
        }
        if let Some(g) = self.graphics.as_mut() {
            for w in &mut g.windows {
                let mut redraw = false;
                if w.resize_settles_at.is_some_and(|at| now >= at) {
                    // Resizing stopped: render sharp at the final size.
                    w.resize_settles_at = None;
                    redraw = true;
                }
                if w.egui_repaint_at.is_some_and(|at| now >= at) {
                    w.egui_repaint_at = None;
                    redraw = true;
                }
                if redraw {
                    w.window().request_redraw();
                }
                for at in [w.resize_settles_at, w.egui_repaint_at].into_iter().flatten() {
                    next = Some(next.map_or(at, |n| n.min(at)));
                }
            }
        }
        event_loop.set_control_flow(match next {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.store_start_options();
        if let Some(p) = self.presentation.as_mut() {
            p.save_notes_on_close();
        }
        // Drops textures and surfaces before the device (see `Graphics`).
        self.graphics = None;
        self.presentation = None;
        log::info!("Exiting");
    }
}

/// Windows 11: the title bar takes the app's dark grey and light text, so it blends into
/// the window instead of standing out in the system's colour (the window's own attributes
/// through DWM; no system setting changes). Older Windows ignores it and keeps the dark
/// title bar from `with_theme`. Elsewhere: nothing.
fn style_title_bar(window: &Window) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute};
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        // COLORREF: 0x00BBGGRR.
        let grey = |g: u8| u32::from(g) * 0x0001_0101;
        for (attribute, colour) in [
            (DWMWA_CAPTION_COLOR, grey(crate::ui::theme::BACKGROUND_GREY)),
            (DWMWA_TEXT_COLOR, grey(crate::ui::theme::TITLE_TEXT_GREY)),
        ] {
            // SAFETY: `hwnd` is this live window; the value is a 4-byte COLORREF.
            let result = unsafe {
                DwmSetWindowAttribute(hwnd, attribute as u32, (&raw const colour).cast(), 4)
            };
            if result != 0 {
                log::debug!("Title bar colour not set (DWM attribute {attribute}: {result:#x}); older Windows?");
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Puts the slides window fullscreen on `monitor`: borderless fullscreen. On macOS with
/// "instant fullscreen" (`instant`, settings panel) it is `set_simple_fullscreen` instead:
/// no Spaces animation and no Space of its own, after moving the window onto the monitor
/// (simple fullscreen uses the window's current one).
fn fullscreen_on(window: &Window, monitor: &monitors::Monitor, instant: bool) {
    #[cfg(target_os = "macos")]
    if instant {
        use winit::platform::macos::WindowExtMacOS;
        window.set_simple_fullscreen(false);
        window.set_fullscreen(None);
        // In points: `monitor.handle.position()` is in the monitor's own pixels, which
        // winit would convert with the window's scale (Retina 2× → half-way onto the panel).
        let (x, y, _, _) = monitor.info.desktop_rect();
        window.set_outer_position(monitors::desktop_position(x, y));
        window.set_simple_fullscreen(true);
        log::info!(
            "Simple fullscreen on {} (window now on {:?})",
            monitor.info.name,
            window.current_monitor().and_then(|m| m.name())
        );
        return;
    }
    let _ = instant;
    window.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor.handle.clone()))));
}

/// Ends the slides window's fullscreen (either kind, see [`fullscreen_on`]).
fn leave_fullscreen(window: &Window) {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowExtMacOS;
        window.set_simple_fullscreen(false);
    }
    window.set_fullscreen(None);
}

/// Un-maximises `window`, moves it onto `monitor` and maximises it there (maximising alone
/// would keep it on its current monitor).
fn maximise_on(window: &Window, monitor: &monitors::MonitorInfo) {
    let (x, y, _, _) = monitor.desktop_rect();
    window.set_maximized(false);
    window.set_outer_position(monitors::desktop_position(x + 40.0, y + 40.0));
    window.set_maximized(true);
}

/// The file name of `path` for messages, or the whole path if it has none.
fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}
