use crate::PaintApp;
use crate::ui::SWATCH_EDGE;
use ::brush::load::PIGMENT_MAX;
use eframe::egui;

const SAMPLE_SIDE: f32 = 28.0;
const PIGMENT_HEIGHT: f32 = 14.0;
const WATER_HEIGHT: f32 = 8.0;
const CORNER: f32 = 2.0;
const WATER_COLOR: egui::Color32 = egui::Color32::from_rgb(90, 150, 220);

impl PaintApp {
    /// GPU から読み戻した値なので数フレーム遅れる
    pub(crate) fn brush_gauge(&self, ui: &mut egui::Ui) {
        let load = self.brush_in_hand();
        let pigment = load.tip_after_refill(self.studio.params()).pigment;
        let total: f32 = pigment.iter().sum();
        let colors = self.studio.palette().pigments.iter().zip(pigment);
        ui.horizontal(|ui| {
            let sample = named_space(ui, egui::vec2(SAMPLE_SIDE, SAMPLE_SIDE), "筆の中身");
            ui.painter().rect(
                sample,
                SAMPLE_SIDE / 2.0,
                self.paint_color(&load),
                SWATCH_EDGE,
                egui::StrokeKind::Inside,
            );
            ui.vertical(|ui| {
                let width = ui.available_width();
                let segments = colors.map(|(p, amount)| {
                    let [r, g, b] = p.rgb;
                    (
                        egui::Color32::from_rgb(r, g, b),
                        filled_width(total) * amount / total.max(f32::EPSILON),
                    )
                });
                let bar = named_space(ui, egui::vec2(width, PIGMENT_HEIGHT), "筆の色");
                draw_bar(ui, bar, segments);
                let bar = named_space(ui, egui::vec2(width, WATER_HEIGHT), "筆の水");
                draw_bar(ui, bar, [(WATER_COLOR, load.water_left())]);
            });
        });
    }
}

fn filled_width(total: f32) -> f32 {
    (total / PIGMENT_MAX).clamp(0.0, 1.0).sqrt()
}

fn named_space(ui: &mut egui::Ui, size: egui::Vec2, name: &str) -> egui::Rect {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name));
    rect
}

fn draw_bar(
    ui: &egui::Ui,
    rect: egui::Rect,
    segments: impl IntoIterator<Item = (egui::Color32, f32)>,
) {
    let painter = ui.painter();
    painter.rect_filled(rect, CORNER, ui.visuals().extreme_bg_color);
    let mut left = rect.min.x;
    for (color, share) in segments {
        let right = (left + rect.width() * share.max(0.0)).min(rect.max.x);
        if right > left {
            painter.rect(
                egui::Rect::from_x_y_ranges(left..=right, rect.y_range()),
                CORNER,
                color,
                SWATCH_EDGE,
                egui::StrokeKind::Inside,
            );
        }
        left = right;
    }
    painter.rect_stroke(rect, CORNER, SWATCH_EDGE, egui::StrokeKind::Inside);
}
