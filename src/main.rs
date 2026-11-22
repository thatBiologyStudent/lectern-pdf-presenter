//! Lectern: a dual-screen PDF presenter (working title: Rust Presenter). See plan.md and
//! steps.md.

// Release builds on Windows are GUI apps without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod gpu;
mod icon;
mod input;
mod monitors;
mod notes;
mod render;
mod state;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use winit::event_loop::EventLoop;

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    log::info!("Lectern {}", env!("CARGO_PKG_VERSION"));

    // A PDF path can come from the OS ("Open with"); without one the start screen shows.
    let pdf = std::env::args_os().nth(1).map(PathBuf::from);

    let event_loop = match EventLoop::<app::AppEvent>::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            fatal_error(&format!("Could not start the windowing system: {err}"));
            return ExitCode::FAILURE;
        }
    };

    let mut app = app::App::new(pdf, event_loop.create_proxy());
    if let Err(err) = event_loop.run_app(&mut app) {
        fatal_error(&format!("The event loop stopped with an error: {err}"));
        return ExitCode::FAILURE;
    }
    // Startup errors are shown here, outside the event loop (see `App::fatal`).
    if let Some(message) = app.fatal.take() {
        fatal_error(&message);
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Shows an error the app can't recover from, as a dialog (release builds have no console).
/// Only call this outside the event loop: see `ui/dialogs.rs`.
fn fatal_error(message: &str) {
    log::error!("{message}");
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Lectern")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}
