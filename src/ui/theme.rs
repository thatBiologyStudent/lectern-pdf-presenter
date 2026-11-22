//! Colours shared by the screens, so they look like one app. The theme is always dark
//! (`EguiLayer::new`), whatever the system's light / dark setting: a dark presenter view is
//! easier on the eyes in a dim lecture hall, and the slides stand out.

/// Background of the start screen, the presenter's menu and status bars, and the title
/// bar (Windows 11, see `app::style_title_bar`).
pub const BACKGROUND_GREY: u8 = 30;
/// Title bar text (Windows only).
#[cfg(windows)]
pub const TITLE_TEXT_GREY: u8 = 220;

/// Links, selections, the drop zone, the chosen screen.
pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x40, 0x8c, 0xd9);
