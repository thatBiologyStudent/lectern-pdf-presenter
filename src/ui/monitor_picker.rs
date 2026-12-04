//! Monitor picker on the start screen (plan.md §9): the monitors drawn to scale in their
//! real arrangement, like the OS display settings. Clicking one makes it the audience screen.

use crate::monitors::MonitorInfo;

/// What the picker shows: the monitors and their current roles.
pub struct Screens<'a> {
    pub monitors: &'a [MonitorInfo],
    /// Gets the slides (fullscreen).
    pub audience: Option<usize>,
    /// Gets the presenter view.
    pub presenter: Option<usize>,
}

use super::theme::ACCENT;
/// Gap between neighbouring monitors in the drawing, in points.
const GAP: f32 = 4.0;

/// Draws the picker into a `width` × `height` area. Returns the index of a clicked monitor.
pub fn show(ui: &mut egui::Ui, screens: &Screens, width: f32, height: f32) -> Option<usize> {
    let (area, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mut clicked = None;
    for (i, rect) in layout(screens.monitors, area).into_iter().enumerate() {
        let m = &screens.monitors[i];
        let rect = rect.shrink(GAP / 2.0);
        let response = ui
            .interact(rect, ui.scope_id().with(("monitor", i)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(details(m));
        if response.clicked() {
            clicked = Some(i);
        }

        let audience = screens.audience == Some(i);
        let presenter = screens.presenter == Some(i);
        let fill = if audience {
            egui::Color32::from_rgb(0x1f, 0x4f, 0x80)
        } else {
            egui::Color32::from_gray(if response.hovered() { 70 } else { 52 })
        };
        let stroke = if response.has_focus() {
            egui::Stroke::new(2.0, egui::Color32::WHITE)
        } else if audience {
            egui::Stroke::new(2.0, ACCENT)
        } else if response.hovered() {
            egui::Stroke::new(1.0, egui::Color32::from_gray(160))
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_gray(90))
        };
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect(rect, 4.0, fill, stroke, egui::StrokeKind::Inside);

        // Number, name, resolution, role: as many lines as fit.
        let role = match (audience, presenter) {
            (true, true) => "AUDIENCE + Presenter",
            (true, false) => "AUDIENCE",
            (false, true) => "Presenter",
            (false, false) => "",
        };
        let lines = [
            (format!("{}", i + 1), 26.0, egui::Color32::WHITE),
            (m.name.clone(), 14.0, egui::Color32::from_gray(230)),
            (
                format!("{}×{} · {:.0} %", m.size.0, m.size.1, m.scale_factor * 100.0),
                12.0,
                egui::Color32::from_gray(170),
            ),
            (
                role.to_owned(),
                13.0,
                if audience { egui::Color32::WHITE } else { egui::Color32::from_gray(200) },
            ),
        ];
        let total: f32 = lines.iter().map(|l| l.1 + 4.0).sum();
        let mut y = rect.center().y - total.min(rect.height() - 8.0) / 2.0;
        for (text, size, color) in lines {
            if y + size > rect.bottom() - 2.0 {
                break;
            }
            painter.text(
                egui::pos2(rect.center().x, y),
                egui::Align2::CENTER_TOP,
                text,
                egui::FontId::proportional(size),
                color,
            );
            y += size + 4.0;
        }
    }
    clicked
}

/// The tooltip: everything else the app knows about a monitor.
fn details(m: &MonitorInfo) -> String {
    let mut parts = vec![m.name.clone(), m.system_name.clone()];
    parts.push(format!("Position {}, {}", m.position.0, m.position.1));
    if let Some(hz) = m.refresh_hz {
        parts.push(format!("{hz:.0} Hz"));
    }
    if m.primary {
        parts.push("Primary display".to_owned());
    }
    if m.built_in {
        parts.push("Built-in display".to_owned());
    }
    if m.mirrored {
        parts.push("Duplicated (mirrored)".to_owned());
    }
    parts.push("Click to show the slides on this screen".to_owned());
    parts.join("\n")
}

/// Where each monitor is drawn: the desktop arrangement scaled uniformly to fit into `area`
/// and centred in it. Same order as `monitors`.
pub fn layout(monitors: &[MonitorInfo], area: egui::Rect) -> Vec<egui::Rect> {
    let Some(first) = monitors.first() else {
        return Vec::new();
    };
    let corner = |m: &MonitorInfo| {
        let (x, y, w, h) = m.desktop_rect();
        (x as f32, y as f32, (x + w) as f32, (y + h) as f32)
    };
    let mut bounds = corner(first);
    for m in monitors {
        let (l, t, r, b) = corner(m);
        bounds = (bounds.0.min(l), bounds.1.min(t), bounds.2.max(r), bounds.3.max(b));
    }
    let (bw, bh) = ((bounds.2 - bounds.0).max(1.0), (bounds.3 - bounds.1).max(1.0));
    let scale = (area.width() / bw).min(area.height() / bh);
    let offset = area.center() - egui::vec2(bw, bh) * scale / 2.0;
    monitors
        .iter()
        .map(|m| {
            let (l, t, r, b) = corner(m);
            egui::Rect::from_min_max(
                offset + egui::vec2(l - bounds.0, t - bounds.1) * scale,
                offset + egui::vec2(r - bounds.0, b - bounds.1) * scale,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        MonitorInfo {
            name: "M".to_owned(),
            system_name: "M".to_owned(),
            position: (x, y),
            size: (w, h),
            scale_factor: 1.0,
            desktop_scale: 1.0,
            refresh_hz: None,
            primary: false,
            built_in: false,
            mirrored: false,
        }
    }

    fn area() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(600.0, 150.0))
    }

    #[test]
    fn three_in_a_row_fill_the_width() {
        let ms = [
            monitor(-1920, 0, 1920, 1080),
            monitor(0, 0, 1920, 1080),
            monitor(1920, 0, 1920, 1080),
        ];
        let r = layout(&ms, area());
        // 5760×1080 into 600×150: width limits, scale 600/5760.
        assert!((r[0].left() - 10.0).abs() < 0.01);
        assert!((r[2].right() - 610.0).abs() < 0.01);
        assert!((r[0].right() - r[1].left()).abs() < 0.01);
        assert!((r[1].width() - 200.0).abs() < 0.01);
        // Centred vertically.
        assert!((r[1].center().y - area().center().y).abs() < 0.01);
    }

    #[test]
    fn keeps_proportions_and_vertical_offsets() {
        // A laptop below-left of a big screen, as in a typical display settings layout.
        let ms = [monitor(0, 0, 3840, 2160), monitor(-1280, 1500, 1280, 800)];
        let r = layout(&ms, area());
        let ratio = |r: egui::Rect| r.width() / r.height();
        assert!((ratio(r[0]) - 3840.0 / 2160.0).abs() < 0.01);
        assert!((ratio(r[1]) - 1280.0 / 800.0).abs() < 0.01);
        assert!(r[1].top() > r[0].top());
        assert!(r[1].right() <= r[0].left() + 0.01);
        assert!(area().expand(0.01).contains_rect(r[0].union(r[1])));
    }

    #[test]
    fn mac_retina_and_beamer_sit_side_by_side() {
        // macOS: winit gives a 2× panel (1440×900 points at 0, 0) as 2880×1800 at 0, 0 and a
        // 1× beamer right of it as 1920×1080 at 1440, 0: the raw pixels would overlap.
        let mut retina = monitor(0, 0, 2880, 1800);
        retina.scale_factor = 2.0;
        retina.desktop_scale = 2.0;
        let beamer = monitor(1440, 0, 1920, 1080);
        assert_eq!(retina.desktop_rect(), (0.0, 0.0, 1440.0, 900.0));
        let r = layout(&[retina, beamer], area());
        assert!((r[0].right() - r[1].left()).abs() < 0.01, "{r:?}");
        let ratio = |r: egui::Rect| r.width() / r.height();
        assert!((ratio(r[0]) - 1.6).abs() < 0.01);
        assert!((r[0].height() / r[1].height() - 900.0 / 1080.0).abs() < 0.01);
    }

    #[test]
    fn single_monitor_is_centred() {
        let r = layout(&[monitor(0, 0, 1920, 1080)], area());
        assert!((r[0].center() - area().center()).length() < 0.01);
        assert!((r[0].height() - 150.0).abs() < 0.01);
    }

    #[test]
    fn no_monitors_no_rects() {
        assert!(layout(&[], area()).is_empty());
    }
}
