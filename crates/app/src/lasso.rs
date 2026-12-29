use crate::PaintApp;
use crate::input::{PointerEvent, PointerPhase};
use ::tool::Tool;
use eframe::egui;

const MIN_LASSO_PX: f32 = 4.0;

impl PaintApp {
    pub(crate) fn flooding(&self) -> bool {
        self.studio.tools().tool() == Tool::Flood
    }

    pub(crate) fn lasso_input(&mut self, events: &[PointerEvent], rect: egui::Rect) {
        for ev in events {
            let at = self.screen_to_texel(ev.pos, rect);
            let at = geom::vec2(at.x, at.y);
            match ev.phase {
                PointerPhase::Down if rect.contains(ev.pos) => {
                    self.dismiss_status_overlay();
                    self.studio.start_lasso(at);
                }
                PointerPhase::Down => {}
                PointerPhase::Move => self.studio.extend_lasso(at),
                PointerPhase::Up => {
                    let texel_px =
                        rect.width() / self.studio.canvas_spec().width as f32 * self.view.zoom();
                    self.studio.flood_lasso(MIN_LASSO_PX / texel_px);
                }
            }
        }
    }

    /// 明暗どちらの下地でも見えるよう黒と白で二重に引く
    pub(crate) fn draw_lasso(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(lasso) = self.studio.lasso() else {
            return;
        };
        let points: Vec<egui::Pos2> = lasso
            .points()
            .iter()
            .map(|p| self.texel_to_screen(egui::pos2(p.x, p.y), rect))
            .collect();
        let painter = ui.painter().with_clip_rect(rect);
        let closing = [points[points.len() - 1], points[0]];
        for (width, color) in [
            (3.0, egui::Color32::from_black_alpha(140)),
            (1.0, egui::Color32::from_white_alpha(230)),
        ] {
            let stroke = egui::Stroke::new(width, color);
            painter.add(egui::Shape::line(points.clone(), stroke));
            painter.extend(egui::Shape::dashed_line(&closing, stroke, 6.0, 5.0));
        }
    }
}
