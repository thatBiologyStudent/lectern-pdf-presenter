//! Build script: tells the app where the vendored PDFium library is, and copies it
//! next to the built executable so `cargo run` works without extra setup.
//!
//! The library itself is downloaded by `scripts/fetch-pdfium.ps1` / `scripts/fetch-pdfium.sh`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    #[cfg(windows)]
    if os == "windows" {
        println!("cargo:rerun-if-changed=assets/lectern.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/lectern.ico")
            .set("ProductName", "Lectern")
            .set("FileDescription", "Lectern PDF Presenter");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Could not embed Windows icon/resources: {err}");
        }
    }

    let (plat_os, sub_dir, file_name) = match os.as_str() {
        "windows" => ("win", "bin", "pdfium.dll"),
        "linux" => ("linux", "lib", "libpdfium.so"),
        "macos" => ("mac", "lib", "libpdfium.dylib"),
        _ => return,
    };
    let plat_arch = match arch.as_str() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return,
    };

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let vendor_dir = manifest_dir
        .join("vendor")
        .join("pdfium")
        .join(format!("{plat_os}-{plat_arch}"))
        .join(sub_dir);
    println!("cargo:rustc-env=PDFIUM_VENDOR_DIR={}", vendor_dir.display());

    let source = vendor_dir.join(file_name);
    println!("cargo:rerun-if-changed={}", source.display());

    if !source.exists() {
        println!(
            "cargo:warning=PDFium not found at {}. Run scripts/fetch-pdfium.ps1 (Windows) or scripts/fetch-pdfium.sh (Linux/macOS).",
            source.display()
        );
        return;
    }

    // OUT_DIR is target/<profile>/build/<package>-<hash>/out, so the executable
    // directory (target/<profile>) is three levels up.
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let Some(profile_dir) = out_dir.ancestors().nth(3) else {
        return;
    };
    let target = profile_dir.join(file_name);

    if is_same_file_content(&source, &target) {
        return;
    }
    if let Err(err) = fs::copy(&source, &target) {
        // On Windows this fails while the app is running and holds the DLL open.
        println!(
            "cargo:warning=Could not copy PDFium to {}: {err}",
            target.display()
        );
    }
}

/// Cheap check that avoids copying a 7 MB library on every build.
fn is_same_file_content(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() <= b.modified().ok(),
        _ => false,
    }
}
