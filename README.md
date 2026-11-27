<p align="center">
  <img src="assets/lectern.png" width="72" alt="Lectern icon">
</p>

<h1 align="center">Lectern</h1>

<p align="center">
  A fast, native dual-screen PDF presenter for Beamer decks and PowerPoint-exported slides, for Windows, Linux, and macOS.
</p>

<p align="center">
  <strong><a href="https://github.com/thatBiologyStudent/lectern-pdf-presenter/releases/latest">Download Latest Release</a></strong>
  &nbsp;·&nbsp;
  <a href="#features">Features</a>
  &nbsp;·&nbsp;
  <a href="#installation">Installation</a>
  &nbsp;·&nbsp;
  <a href="#key-bindings">Key Bindings</a>
  &nbsp;·&nbsp;
  <a href="#building-from-source">Build from Source</a>
</p>

---

Lectern replaces tools like `pdfpc` with a lightweight native GPU-rendered presenter built in Rust (`winit` + `wgpu` + `egui` + PDFium). It opens a borderless fullscreen **Audience** window on the projector and a **Presenter** window on your laptop with your current slide, next slide preview, formatted speaker notes, countdown timer, and logical slide counter.

## Screenshots

| Presenter View (with overlays & Markdown notes) | Start Screen & Monitor Picker |
|---|---|
| ![Presenter View](docs/screenshots/presenter-view.png) | ![Start Screen](docs/screenshots/start-screen.png) |

| Beamer Split-Page Notes (`show notes on second screen=right`) |
|---|
| ![Beamer Split-Page Notes](docs/screenshots/beamer-notes.png) |

## Features

### Dual-Screen Presentation & Monitor Management
- **Borderless fullscreen without flicker:** Uses borderless fullscreen on the chosen audience monitor — no resolution switching, no "no signal" flash when starting or ending a talk.
- **Visual monitor picker:** Displays all connected monitors in their real physical desktop layout with names, resolutions, and DPI scaling, plus an **Identify screens** button that flashes matching numbers on every monitor.
- **Per-setup memory:** Automatically picks an external monitor for the audience by default and remembers your choice per monitor setup.
- **Swap & move on the fly:** Press `S` to swap Presenter and Audience screens or `M` to cycle the slides to the next monitor.
- **Hotplug & Duplicate-mode recovery:** If the projector is unplugged mid-talk (or Windows switches to *Duplicate*), Lectern hides the audience window so slides never cover your presenter notes, shows a clear notice, and automatically restores fullscreen slides when the projector returns.
- **Auto-hiding cursor & keep-awake:** Hides the mouse pointer on the audience screen after inactivity (configurable delay) and prevents the display or system from sleeping during a talk.

### Fast, Sharp PDF Rendering
- **Background PDFium render thread:** Renders pages asynchronously at each monitor's exact physical pixel size (including mixed-DPI setups like 150% laptop + 100% projector).
- **CPU & GPU caches:** Renders adjacent slides ahead of time for instant page turns while keeping memory usage low.
- **Encrypted PDFs:** Handles permission-protected PDFs automatically and prompts for a password (never stored on disk) when required.
- **Live PDF hot reload:** Recompile your LaTeX deck mid-talk and Lectern reloads the updated PDF seamlessly without blanking the projector, keeping your current frame and overlay step (even if slides were inserted or removed before it).

### Built for Beamer (and PowerPoint PDFs)
- **Logical slides & overlays:** Groups Beamer overlays by PDF page label so the counter shows e.g. `Slide 2/6 (2/3)`. Navigate step-by-step with `→` / `←` or skip entire overlay groups with `Shift+→` / `Shift+←` (`Ctrl+→` / `Ctrl+←`).
- **Beamer split-page notes:** Automatically detects `show notes on second screen=right|left|top|bottom` (and corrects `pgfpages` off-by-one page labels), cropping the slide half for the audience and the notes half for the presenter.

### Markdown Notes & Prepare Mode
- **Sidecar Markdown notes (`<talk>.notes.md`):** Write and format speaker notes per logical slide — or per individual overlay step (`## 5, step 2`) — right inside Lectern.
- **Prepare mode:** Slide thumbnail strip, Markdown editor with formatting toolbar (`B`, `I`, `H`, lists), live Formatted preview, and 1-second atomic autosave. A sharp slide magnifier (`Ctrl` + mouse wheel or the − / + bar), and a resizable thumbnail strip and slide / notes split.
- **Live external editing & deck resilience:** Watches `<talk>.notes.md` for external edits, re-matches notes by slide title if slide numbers shift after recompiling, and lists unmatched notes under **Orphaned notes** so nothing is lost.
- **Safe during talks:** Notes are locked during a live presentation (click the lock icon to unlock) and editable during rehearsals.

### Presenter Controls & Safety
- **Countdown timer:** Waits for your first page turn (or starts manually), counts down from your configured talk length, turns **yellow** and **red** at configurable thresholds, and counts up overtime with `+`.
- **Blank / White / Freeze:** `B`/`.` blacks out the projector, `W`/`,` whites it out, and `F` freezes the audience screen while you browse ahead.
- **Clicker-friendly:** Navigation works regardless of whether the Presenter or Audience window has focus. Pressing a clicker next/prev key while the "End the talk?" confirmation is open dismisses the prompt and turns the page instead of ending the talk.
- **Rehearsal mode & Settings:** Practice on a single monitor with a toggleable slides window, and customize notes size, next-preview mode (next page vs. next logical slide), default Beamer notes layout, warning thresholds, and pointer hide delay (`Ctrl+,`).
- **Resizable presenter view:** Drag the line between the Next preview and the notes to give your notes more room (in a talk and in a rehearsal); Lectern remembers it.

## Installation

### Prerequisites for End Users
**None.** Prebuilt releases bundle PDFium (`pdfium.dll`, `libpdfium.so`, or `libpdfium.dylib`) and all required runtime assets.

Download the latest build from **[Releases](https://github.com/thatBiologyStudent/lectern-pdf-presenter/releases/latest)**:

- **Windows (x64):**
  - **Installer (recommended):** Run `lectern-<version>-windows-x64-setup.exe`. Supports custom install path, Start Menu / optional Desktop shortcut, clean uninstall in *Settings → Apps*, and adds **"Open with → Lectern"** for `.pdf` files without changing your default PDF viewer.
  - **Portable:** Extract `lectern-<version>-windows-x64.zip` and run `lectern.exe` (keep `pdfium.dll` in the same folder).
- **macOS (Apple Silicon `arm64` & Intel `x64`):**
  - Download `lectern-<version>-macos-arm64.zip` or `lectern-<version>-macos-x64.zip`, unzip, and move `Lectern.app` to `/Applications`.
  - *Note:* Release builds are ad-hoc signed. On first launch, if macOS Gatekeeper warns that the developer cannot be verified, right-click `Lectern.app` → **Open**, or run `xattr -dr com.apple.quarantine /Applications/Lectern.app`.
- **Linux (x64):**
  - Extract `lectern-<version>-linux-x64.tar.gz` and run `./install.sh` (installs per-user to `~/.local/share/lectern`, links `~/.local/bin/lectern`, and registers the desktop entry & icon for **"Open with → Lectern"** without requiring root or changing your default PDF viewer).
  - Requires standard Wayland or X11 graphics libraries (Vulkan/OpenGL).

## Key Bindings

| Category | Key / Input | Action |
|---|---|---|
| **Pages** | `→` `↓` `Page Down` `Space` `Enter` | Next page |
| | Left click on slide | Next page |
| | `←` `↑` `Page Up` `Backspace` | Previous page |
| | `Shift+→` / `Shift+←` (or `Ctrl+→` / `Ctrl+←`) | Next / previous logical slide (skips overlays) |
| | `Home` / `End` | First / last page |
| | Digits + `Enter` | Jump to page number |
| | `F5` | Start from page 1 (start screen) / jump to page 1 (during talk) |
| **Beamer** | `B` or `.` | Toggle black audience screen |
| | `W` or `,` | Toggle white audience screen |
| | `F` | Freeze audience screen while presenter browses |
| | `S` | Swap Presenter and Audience screens |
| | `M` | Move Audience slides to next monitor |
| **Timer** | `T` | Start timer |
| | `P` or click timer | Pause / resume timer |
| | `R` | Reset timer |
| **Notes** | `+` / `-` | Increase / decrease notes font size |
| | `Page Up` / `Page Down` (in Prepare mode) | Previous / next slide while typing |
| **Window** | `Ctrl+O` | Open PDF |
| | `Esc` / `Ctrl+W` | End talk (asks confirmation; `Esc` again confirms) |
| | `Q` / `Ctrl+Q` | Quit Lectern (asks during talk; `Q` again confirms) |
| | `Ctrl+M` | Show / hide menu bar |
| | `Ctrl+,` | Open Settings |
| | `F1` | Show key bindings help |
| | `Ctrl+D` | Toggle render cache debug overlay |

## Beamer Split-Page Notes

Add `\setbeameroption{show notes on second screen=right}` (or `left`, `top`, `bottom`) to your Beamer preamble. Lectern detects the wide/tall page aspect ratio automatically and shows only the slide half on the projector while displaying the notes half in the presenter view. You can also override the layout per PDF on the start screen or set a default in **Settings** (`Ctrl+,`).

## Markdown Notes & Prepare Mode

Click **Edit notes…** on the start screen to open Prepare mode. Notes are stored alongside your PDF as `<your-deck>.notes.md`:

```markdown
## 1 · Title Slide
Welcome everyone!

## 2, step 2 · Key Idea
Shown specifically on overlay step 2 of slide 2.
```

- Headings use `## <label> · <title>` (or `## <label>, step <n> · <title>` for per-overlay notes).
- Supported formatting: `#`/`###` headings, `**bold**` (highlighted), `*italic*`, `` `inline code` ``, fenced code blocks, bullet/numbered lists, blockquotes (`>`), and `---` rules.
- **Zoom into a slide:** hold `Ctrl` and turn the mouse wheel over the slide (or use the **− / +** bar in its corner), drag to move around, double-click to see the whole slide again.
- **Make room:** drag the edge of the thumbnail strip, or the line between the slide and the notes; Lectern remembers both.

## Troubleshooting

- **Windows shows "Your displays are duplicated":** Press `Win+P` and choose **Extend** so the projector is a separate display. Lectern will automatically restore fullscreen slides once extended.
- **macOS fullscreen switches Spaces or hides other windows:** Enable **"Instant fullscreen"** in Lectern's Settings (`Ctrl+,`) to use macOS simple fullscreen instead of a separate Space.
- **Custom PDFium location:** Set `LECTERN_PDFIUM=/path/to/folder` to load `pdfium.dll` / `libpdfium.so` / `libpdfium.dylib` from a custom directory.

## Building from Source

### Prerequisites
- [Rust](https://rustup.rs/) (stable toolchain, edition 2024)
- **Linux only:** `pkg-config`, `libwayland-dev`, `libxkbcommon-dev`, `libx11-dev`, `libxcursor-dev`, `libxi-dev`, `libxrandr-dev`
- **Windows installer (optional):** [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe`)

### Steps
1. Download the checksum-verified prebuilt PDFium library into `vendor/pdfium/`:
   ```powershell
   # Windows
   powershell -ExecutionPolicy Bypass -File scripts\fetch-pdfium.ps1
   ```
   ```sh
   # Linux / macOS
   scripts/fetch-pdfium.sh
   ```
2. Build and run:
   ```sh
   cargo build --release
   cargo test
   ```
   `build.rs` automatically copies the PDFium shared library next to the built binary in `target/release/`.

## License & Attribution

Lectern is licensed under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)) — free, open-source, and share-alike.

Lectern builds on the work of these open-source projects:
- **[PDFium](https://pdfium.googlesource.com/pdfium/)** (BSD-3-Clause / Apache-2.0) via prebuilt binaries from **[bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)** (`LICENSE-PDFIUM.txt` is bundled with every release).
- **[pdfium-render](https://github.com/ajrcarey/pdfium-render)** (MIT / Apache-2.0) — Rust bindings for PDFium.
- **[egui](https://github.com/emilk/egui)**, **egui-winit**, **egui-wgpu** (MIT / Apache-2.0) — immediate-mode GUI.
- **[wgpu](https://github.com/gfx-rs/wgpu)** (MIT / Apache-2.0) — cross-platform GPU rendering.
- **[winit](https://github.com/rust-windowing/winit)** (Apache-2.0) — cross-platform windowing and input.
- **[rfd](https://github.com/PolyMeilex/rfd)**, **[notify](https://github.com/notify-rs/notify)**, **[keepawake](https://github.com/segevfiner/keepawake-rs)**, and other Rust ecosystem crates listed in [Cargo.toml](Cargo.toml).
