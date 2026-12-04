//! Monitor listing, beamer selection, hotplug, swap screens (plan.md §4).
//!
//! The decisions (which monitor gets the slides by default, what counts as "the same
//! setup") are pure functions on [`MonitorInfo`] so they can be unit-tested without
//! real screens.

use winit::monitor::MonitorHandle;
use winit::window::Window;

/// What the app knows about one monitor. `position` and `size` are winit's physical
/// pixels. On Windows and X11 these share one desktop coordinate space; on macOS each
/// monitor's are its own points times its own scale, so a 2× Retina panel and a 1× beamer
/// don't fit together. Use [`MonitorInfo::desktop_rect`] to lay out or place windows.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// Human-readable name: the monitor's own name from its EDID ("DELL U2419H"),
    /// "Built-in display" for a laptop panel, or the system name if neither is known.
    pub name: String,
    /// The OS name (Windows: `\\.\DISPLAY1`). Can change when screens are plugged in.
    pub system_name: String,
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub scale_factor: f64,
    /// Divides `position` and `size` into the desktop's common units: 1 on Windows / Linux,
    /// `scale_factor` on macOS (points).
    pub desktop_scale: f64,
    pub refresh_hz: Option<f32>,
    pub primary: bool,
    /// A laptop's own panel (never the default beamer).
    pub built_in: bool,
    /// This desktop area is shown on several screens (Windows "Duplicate" mode).
    pub mirrored: bool,
}

impl MonitorInfo {
    /// How a remembered monitor is recognised: name and resolution (plan.md §4).
    /// Two identical monitors at the same resolution share a key; the first one wins.
    pub fn key(&self) -> String {
        format!("{} {}x{}", self.name, self.size.0, self.size.1)
    }

    /// The monitor's area (x, y, width, height) in the units windows are placed with: one
    /// coordinate space for all monitors (physical pixels; points on macOS). Pass the
    /// numbers to [`desktop_position`] / [`desktop_size`].
    pub fn desktop_rect(&self) -> (f64, f64, f64, f64) {
        let s = if self.desktop_scale > 0.0 { self.desktop_scale } else { 1.0 };
        (
            f64::from(self.position.0) / s,
            f64::from(self.position.1) / s,
            f64::from(self.size.0) / s,
            f64::from(self.size.1) / s,
        )
    }
}

/// A window position in desktop units (see [`MonitorInfo::desktop_rect`]). On macOS a
/// logical position: winit would otherwise convert physical pixels with the *window's*
/// scale factor, putting a window meant for a 1× beamer next to a Retina panel onto the
/// panel (the v0.1.2 "slides never appeared" bug).
pub fn desktop_position(x: f64, y: f64) -> winit::dpi::Position {
    if cfg!(target_os = "macos") {
        winit::dpi::LogicalPosition::new(x, y).into()
    } else {
        winit::dpi::PhysicalPosition::new(x.round() as i32, y.round() as i32).into()
    }
}

/// A window size in desktop units (see [`desktop_position`]).
pub fn desktop_size(width: f64, height: f64) -> winit::dpi::Size {
    if cfg!(target_os = "macos") {
        winit::dpi::LogicalSize::new(width, height).into()
    } else {
        winit::dpi::PhysicalSize::new(width.round().max(1.0) as u32, height.round().max(1.0) as u32).into()
    }
}

/// A monitor: what we know about it plus winit's handle to put windows on it.
#[derive(Debug, Clone)]
pub struct Monitor {
    pub info: MonitorInfo,
    pub handle: MonitorHandle,
}

/// All monitors, ordered left to right (then top to bottom) like the OS settings show them.
pub fn list(window: &Window) -> Vec<Monitor> {
    let primary = window.primary_monitor();
    let names = platform_names();
    let mut monitors: Vec<Monitor> = window
        .available_monitors()
        .map(|handle| {
            let system_name = handle.name().unwrap_or_else(|| "Unknown monitor".to_owned());
            let extra = names.iter().find(|n| n.system_name == system_name);
            let built_in = extra.is_some_and(|n| n.built_in);
            let name = match extra {
                Some(n) if !n.friendly.is_empty() => n.friendly.clone(),
                _ if built_in => "Built-in display".to_owned(),
                _ => system_name.clone(),
            };
            let position = handle.position();
            let size = handle.size();
            Monitor {
                info: MonitorInfo {
                    name,
                    system_name,
                    position: (position.x, position.y),
                    size: (size.width, size.height),
                    scale_factor: handle.scale_factor(),
                    desktop_scale: if cfg!(target_os = "macos") { handle.scale_factor() } else { 1.0 },
                    refresh_hz: handle.refresh_rate_millihertz().map(|mhz| mhz as f32 / 1000.0),
                    primary: primary.as_ref() == Some(&handle),
                    built_in,
                    mirrored: extra.is_some_and(|n| n.mirrored),
                },
                handle,
            }
        })
        .collect();
    monitors.sort_by(|a, b| {
        let (ax, ay, _, _) = a.info.desktop_rect();
        let (bx, by, _, _) = b.info.desktop_rect();
        ax.total_cmp(&bx).then(ay.total_cmp(&by))
    });
    monitors
}

/// Index of the monitor `window` is on (mostly), if it is in `monitors`.
pub fn index_of_window(monitors: &[Monitor], window: &Window) -> Option<usize> {
    let current = window.current_monitor()?;
    monitors.iter().position(|m| m.handle == current)
}

/// Where the audience screen of a running talk is now (hotplug, plan.md §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beamer {
    /// Connected as its own screen: index into the monitor list.
    Here(usize),
    /// Not connected.
    Gone,
    /// Windows shows the same picture on it as on another screen ("Duplicate"), e.g. after
    /// a projector was plugged back in. The slides can't go there without covering the
    /// presenter view.
    Duplicated,
}

/// Finds the talk's audience screen `target` among `monitors`: by system name (survives a
/// resolution change), else by the monitor's own name (survives another port). A screen
/// that is mirrored, or is the one the presenter view is on (`presenter`), never counts:
/// fullscreen slides there would hide the presenter view.
pub fn find_beamer(target: &MonitorInfo, monitors: &[MonitorInfo], presenter: Option<usize>) -> Beamer {
    let usable = |i: &usize| Some(*i) != presenter && !monitors[*i].mirrored;
    let found = (0..monitors.len())
        .filter(usable)
        .find(|&i| monitors[i].system_name == target.system_name)
        .or_else(|| (0..monitors.len()).filter(usable).find(|&i| monitors[i].name == target.name));
    match found {
        Some(i) => Beamer::Here(i),
        None if monitors.iter().any(|m| m.mirrored) => Beamer::Duplicated,
        None => Beamer::Gone,
    }
}

/// A key for "this combination of monitors", independent of their order. The beamer
/// choice is remembered per setup (plan.md §9), e.g. "home with beamer" vs. "lecture hall".
pub fn setup_key(monitors: &[MonitorInfo]) -> String {
    let mut keys: Vec<String> = monitors.iter().map(MonitorInfo::key).collect();
    keys.sort();
    keys.join(" + ")
}

/// True when there is nowhere else to put the slides. Windows reports duplicated
/// ("mirrored") screens as one monitor, so that case is included; `MonitorInfo::mirrored`
/// tells the notice whether to say "set displays to Extend" or "connect a second screen".
pub fn single_display(monitors: &[MonitorInfo]) -> bool {
    monitors.len() <= 1
}

/// The monitor that gets the slides by default (plan.md §4):
/// 1. the monitor remembered for this setup (`remembered` = its [`MonitorInfo::key`]),
/// 2. otherwise a monitor other than the one showing the start screen, preferring
///    external screens over a laptop's built-in panel and non-primary over primary,
/// 3. otherwise the start screen's own monitor (rehearsal on one screen).
///
/// `start_screen` is the index of the monitor showing the start screen, if known.
/// Returns `None` only when there are no monitors at all.
pub fn default_audience(
    monitors: &[MonitorInfo],
    remembered: Option<&str>,
    start_screen: Option<usize>,
) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(key) = remembered
        && let Some(i) = monitors.iter().position(|m| m.key() == key)
    {
        return Some(i);
    }
    let others = (0..monitors.len()).filter(|&i| Some(i) != start_screen);
    // `min_by_key` keeps the first of equals, so ties go to the leftmost monitor.
    if let Some(i) = others.min_by_key(|&i| (monitors[i].built_in, monitors[i].primary)) {
        return Some(i);
    }
    Some(start_screen.unwrap_or(0))
}

/// The monitor that gets the presenter view: the one showing the start screen, unless the
/// slides go there; then another one (a laptop's built-in panel first, then the primary
/// display, then the leftmost). With one monitor it is the audience monitor (rehearsal).
pub fn presenter_screen(
    monitors: &[MonitorInfo],
    audience: Option<usize>,
    start_screen: Option<usize>,
) -> Option<usize> {
    if let Some(s) = start_screen
        && s < monitors.len()
        && Some(s) != audience
    {
        return Some(s);
    }
    (0..monitors.len())
        .filter(|&i| Some(i) != audience)
        .min_by_key(|&i| (!monitors[i].built_in, !monitors[i].primary))
        .or(audience)
}

/// Extra per-monitor facts the OS knows but winit doesn't expose.
struct PlatformName {
    system_name: String,
    friendly: String,
    built_in: bool,
    mirrored: bool,
}

#[cfg(windows)]
fn platform_names() -> Vec<PlatformName> {
    windows_names::query()
}

#[cfg(not(windows))]
fn platform_names() -> Vec<PlatformName> {
    Vec::new()
}

#[cfg(windows)]
mod windows_names {
    //! Monitor names from the Windows display configuration API (the names shown in
    //! Settings → Display), matched to winit's monitors by GDI name (`\\.\DISPLAY1`).

    use super::PlatformName;
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;

    pub(super) fn query() -> Vec<PlatformName> {
        let mut names: Vec<PlatformName> = Vec::new();
        for (gdi, friendly, built_in) in active_paths() {
            match names.iter_mut().find(|n| n.system_name == gdi) {
                // One source shown on several screens: duplicated ("mirrored") displays.
                Some(existing) => {
                    existing.mirrored = true;
                    if !friendly.is_empty() {
                        existing.friendly = if existing.friendly.is_empty() {
                            friendly
                        } else {
                            format!("{} + {friendly}", existing.friendly)
                        };
                    }
                    existing.built_in &= built_in;
                }
                None => names.push(PlatformName {
                    system_name: gdi,
                    friendly,
                    built_in,
                    mirrored: false,
                }),
            }
        }
        names
    }

    /// (GDI source name, monitor friendly name, built-in panel) for each active display path.
    fn active_paths() -> Vec<(String, String, bool)> {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: plain out-parameters.
        let status = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if status != ERROR_SUCCESS {
            log::warn!("GetDisplayConfigBufferSizes failed ({status})");
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        // SAFETY: the buffers have the sizes we pass; the counts are updated to what was written.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            log::warn!("QueryDisplayConfig failed ({status})");
            return Vec::new();
        }
        paths.truncate(path_count as usize);

        let mut result = Vec::new();
        for path in &paths {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            // SAFETY: each header sits at the start of its struct and states that struct's size.
            let ok = unsafe {
                DisplayConfigGetDeviceInfo(&mut source.header) == 0
                    && DisplayConfigGetDeviceInfo(&mut target.header) == 0
            };
            if !ok {
                continue;
            }
            let built_in = matches!(
                target.outputTechnology,
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                    | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                    | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
            );
            result.push((
                from_wide(&source.viewGdiDeviceName),
                from_wide(&target.monitorFriendlyDeviceName),
                built_in,
            ));
        }
        result
    }

    fn from_wide(buffer: &[u16]) -> String {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, w: u32, h: u32, primary: bool, built_in: bool) -> MonitorInfo {
        MonitorInfo {
            name: name.to_owned(),
            system_name: format!(r"\\.\{name}"),
            position: (x, 0),
            size: (w, h),
            scale_factor: 1.0,
            desktop_scale: 1.0,
            refresh_hz: Some(60.0),
            primary,
            built_in,
            mirrored: false,
        }
    }

    fn laptop_and_beamer() -> Vec<MonitorInfo> {
        vec![
            monitor("Built-in display", 0, 2560, 1600, true, true),
            monitor("EPSON PJ", 2560, 1920, 1080, false, false),
        ]
    }

    #[test]
    fn the_beamer_is_found_again_after_hotplug() {
        let setup = laptop_and_beamer();
        let beamer = setup[1].clone();
        assert_eq!(find_beamer(&beamer, &setup, Some(0)), Beamer::Here(1));
        // Unplugged.
        assert_eq!(find_beamer(&beamer, &setup[..1], Some(0)), Beamer::Gone);
        // Back at another resolution: the system name still matches.
        let mut other_mode = setup.clone();
        other_mode[1].size = (1280, 800);
        assert_eq!(find_beamer(&beamer, &other_mode, Some(0)), Beamer::Here(1));
        // Back on another port (new system name): the monitor's name matches.
        let mut other_port = setup.clone();
        other_port[1].system_name = r"\\.\DISPLAY7".to_owned();
        assert_eq!(find_beamer(&beamer, &other_port, Some(0)), Beamer::Here(1));
        // Back, but Windows duplicates the screens: one mirrored monitor.
        let mut duplicated = setup[..1].to_vec();
        duplicated[0].mirrored = true;
        assert_eq!(find_beamer(&beamer, &duplicated, Some(0)), Beamer::Duplicated);
        // The mirrored monitor even has the beamer's system name: still not usable.
        duplicated[0].system_name = beamer.system_name.clone();
        assert_eq!(find_beamer(&beamer, &duplicated, None), Beamer::Duplicated);
        // Never the presenter view's screen, even if its name matches.
        let mut same_name = setup.clone();
        same_name[0].system_name = beamer.system_name.clone();
        same_name[1].system_name = r"\\.\DISPLAY9".to_owned();
        assert_eq!(find_beamer(&beamer, &same_name, Some(0)), Beamer::Here(1));
        assert_eq!(find_beamer(&beamer, &setup[..1], None), Beamer::Gone, "another monitor isn't the beamer");
    }

    #[test]
    fn presenter_is_the_start_screen_when_free() {
        let ms = laptop_and_beamer();
        assert_eq!(presenter_screen(&ms, Some(1), Some(0)), Some(0));
    }

    #[test]
    fn presenter_moves_away_from_the_audience_screen() {
        // The start window is on the beamer and the user keeps the slides there.
        let ms = laptop_and_beamer();
        assert_eq!(presenter_screen(&ms, Some(1), Some(1)), Some(0));
        // Three screens, start window on the audience one: built-in panel first.
        let ms = vec![
            monitor("A", 0, 1920, 1080, true, false),
            monitor("Built-in display", 1920, 1920, 1080, false, true),
            monitor("B", 3840, 1920, 1080, false, false),
        ];
        assert_eq!(presenter_screen(&ms, Some(2), Some(2)), Some(1));
        // Without a built-in panel: the primary display.
        let ms = vec![
            monitor("A", 0, 1920, 1080, false, false),
            monitor("B", 1920, 1920, 1080, true, false),
            monitor("C", 3840, 1920, 1080, false, false),
        ];
        assert_eq!(presenter_screen(&ms, Some(0), None), Some(1));
    }

    #[test]
    fn presenter_shares_the_only_screen() {
        let ms = vec![monitor("A", 0, 1920, 1080, true, false)];
        assert_eq!(presenter_screen(&ms, Some(0), Some(0)), Some(0));
        assert_eq!(presenter_screen(&[], None, None), None);
    }

    #[test]
    fn no_monitors_gives_none() {
        assert_eq!(default_audience(&[], None, None), None);
    }

    #[test]
    fn one_monitor_is_rehearsal_on_that_monitor() {
        let one = vec![monitor("Built-in display", 0, 1920, 1080, true, true)];
        assert_eq!(default_audience(&one, None, Some(0)), Some(0));
        assert_eq!(default_audience(&one, None, None), Some(0));
        assert!(single_display(&one));
    }

    #[test]
    fn picks_the_monitor_without_the_start_screen() {
        let m = laptop_and_beamer();
        assert_eq!(default_audience(&m, None, Some(0)), Some(1));
        // Start screen dragged onto the beamer: the laptop gets the slides.
        assert_eq!(default_audience(&m, None, Some(1)), Some(0));
        assert!(!single_display(&m));
    }

    #[test]
    fn unknown_start_screen_prefers_external_non_primary() {
        let m = laptop_and_beamer();
        assert_eq!(default_audience(&m, None, None), Some(1));
    }

    #[test]
    fn three_monitors_prefer_an_external_screen() {
        let m = vec![
            monitor("DELL U2419H", -1920, 1920, 1080, false, false),
            monitor("Built-in display", 0, 2560, 1600, true, true),
            monitor("EPSON PJ", 2560, 1920, 1080, false, false),
        ];
        // Start screen on the laptop: both externals qualify, the leftmost wins.
        assert_eq!(default_audience(&m, None, Some(1)), Some(0));
        // Start screen on the Dell: the projector, not the laptop panel.
        assert_eq!(default_audience(&m, None, Some(0)), Some(2));
    }

    #[test]
    fn remembered_monitor_wins_when_present() {
        let m = laptop_and_beamer();
        let laptop = m[0].key();
        assert_eq!(default_audience(&m, Some(&laptop), Some(0)), Some(0));
        assert_eq!(default_audience(&m, Some("EPSON PJ 1920x1080"), Some(1)), Some(1));
    }

    #[test]
    fn remembered_monitor_missing_falls_back() {
        let m = laptop_and_beamer();
        assert_eq!(default_audience(&m, Some("BenQ 1280x800"), Some(0)), Some(1));
        // Same projector at another resolution is a different key.
        assert_eq!(default_audience(&m, Some("EPSON PJ 1280x800"), Some(1)), Some(0));
    }

    #[test]
    fn setup_key_ignores_order() {
        let m = laptop_and_beamer();
        let reversed: Vec<_> = m.iter().rev().cloned().collect();
        assert_eq!(setup_key(&m), setup_key(&reversed));
        assert_eq!(
            setup_key(&m),
            "Built-in display 2560x1600 + EPSON PJ 1920x1080"
        );
    }

    #[test]
    fn duplicated_pair_plus_extended_screen_is_not_single() {
        // Laptop and beamer duplicated (one desktop area), plus an extended monitor.
        let mut m = laptop_and_beamer();
        m[0].mirrored = true;
        assert!(!single_display(&m));
        m.truncate(1);
        assert!(single_display(&m));
    }
}
