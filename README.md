# Lectern

A fast dual-screen PDF presenter for Beamer and PowerPoint-exported slides,
for Windows, Linux and macOS.

- **Audience window:** borderless fullscreen on the beamer, slide only.
- **Presenter window:** current slide, next slide, notes, timer and slide counter.

## Building

Requirements: a Rust toolchain (ustup, stable).

PDF rendering uses PDFium. Download the prebuilt library (bblanchon/pdfium-binaries,
checksum-verified) once into endor/pdfium/:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch-pdfium.ps1
```

```sh
scripts/fetch-pdfium.sh   # Linux / macOS
```

Then build. The build copies the PDFium library next to the executable:

```sh
cargo build --release
```
