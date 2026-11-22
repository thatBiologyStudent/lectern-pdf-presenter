//! "Identify screens" (plan.md §9): a big number on each monitor, the same number the
//! monitor picker shows, so it is clear which drawn screen is which real one.

/// Blue of the picker's audience screen, so the windows look like part of the picker.
const FILL: egui::Color32 = egui::Color32::from_rgb(0x1f, 0x4f, 0x80);
const BORDER: egui::Color32 = egui::Color32::from_rgb(0x40, 0x8c, 0xd9);

/// Draws the whole identify window: `number` large, `name` below it.
pub fn show(ctx: &egui::Context, number: usize, name: &str) {
    ctx.root_ui(|root| {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(FILL))
            .show(root, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter();
                painter.rect_stroke(
                    rect,
                    0.0,
                    egui::Stroke::new(6.0, BORDER),
                    egui::StrokeKind::Inside,
                );
                let h = rect.height();
                painter.text(
                    rect.center() - egui::vec2(0.0, h * 0.08),
                    egui::Align2::CENTER_CENTER,
                    number.to_string(),
                    egui::FontId::proportional(h * 0.55),
                    egui::Color32::WHITE,
                );
                painter.text(
                    egui::pos2(rect.center().x, rect.bottom() - h * 0.14),
                    egui::Align2::CENTER_CENTER,
                    name,
                    egui::FontId::proportional((h * 0.08).max(12.0)),
                    egui::Color32::from_gray(220),
                );
            });
    });
}
