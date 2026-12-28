use crate::PaintApp;
use ::brush::load::{BrushLoad, CLEAN_EPS};
use ::tool::{Tool, WetTool};
use eframe::egui;
use std::f32::consts::{FRAC_PI_2, TAU};

const BAND_WIDTH: f32 = 6.0;
const TRACK_WIDTH: f32 = 2.0;
const EDGE_WIDTH: f32 = 1.5;
const BAND_GAP: f32 = 3.0;
const BAND_MIN_RADIUS: f32 = 15.0;
/// 混色皿(256px)の中に収まる大きさ
const BAND_MAX_RADIUS: f32 = 100.0;
const BAND_EDGE: egui::Color32 = egui::Color32::from_rgba_premultiplied(17, 19, 27, 140);
const BAND_TRACK: egui::Color32 = egui::Color32::from_rgba_premultiplied(184, 184, 184, 184);
const BAND_END: egui::Color32 = egui::Color32::from_rgb(30, 34, 48);
const CLEAR_WATER: egui::Color32 = egui::Color32::from_rgb(250, 252, 255);
const CLEAR_WATER_CORE: egui::Color32 = egui::Color32::from_rgb(90, 150, 220);
const CLEAR_WATER_CORE_WIDTH: f32 = 2.5;

struct Filling {
    color: egui::Color32,
    /// 薄い青の絵の具と見分けるため、色のない水は帯の中に線を通す
    core: Option<egui::Color32>,
}

impl PaintApp {
    pub(crate) fn draw_brush_cursor(
        &self,
        painter: &egui::Painter,
        center: egui::Pos2,
        radius: f32,
    ) -> f32 {
        // 明暗どちらの下地でも見えるよう黒→白の二重リングにする
        painter.circle_stroke(
            center,
            radius + 0.5,
            (1.5, egui::Color32::from_black_alpha(140)),
        );
        painter.circle_stroke(center, radius, (1.0, egui::Color32::from_white_alpha(210)));
        if self.studio.tools().tool() != Tool::Wet(WetTool::Paint) {
            return radius;
        }
        let load = self.brush_in_hand();
        let band = band_radius(radius);
        draw_band(
            painter,
            center,
            band,
            load.water_left(),
            &self.filling(&load),
        );
        radius.max(band + BAND_WIDTH / 2.0)
    }

    fn filling(&self, load: &BrushLoad) -> Filling {
        if load.tip_after_refill(self.studio.params()).pigment_total() < CLEAN_EPS {
            Filling {
                color: CLEAR_WATER,
                core: Some(CLEAR_WATER_CORE),
            }
        } else {
            Filling {
                color: self.paint_color(load),
                core: None,
            }
        }
    }

    pub(crate) fn brush_in_hand(&self) -> BrushLoad {
        if self.studio.is_painting() || self.mixpad.painting {
            self.studio.brush()
        } else {
            self.studio.brush_for_next_stroke()
        }
    }

    pub(crate) fn paint_color(&self, load: &BrushLoad) -> egui::Color32 {
        let params = self.studio.params();
        let on_paper = params.pigment_left_on_dry_paper(load.tip_after_refill(params).pigment);
        let [r, g, b] = mix::rgb_on_paper(self.studio.palette(), &on_paper, params.pigment_density);
        egui::Color32::from_rgb(r, g, b)
    }
}

fn band_radius(brush_radius: f32) -> f32 {
    let offset = BAND_GAP + BAND_WIDTH / 2.0;
    let outside = (brush_radius + offset).max(BAND_MIN_RADIUS);
    if outside <= BAND_MAX_RADIUS {
        outside
    } else {
        (brush_radius - offset).min(BAND_MAX_RADIUS)
    }
}

fn draw_band(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    water: f32,
    filling: &Filling,
) {
    let arc = |turn: f32, width: f32, color: egui::Color32| {
        let stroke = egui::Stroke::new(width, color);
        let mut points = arc_from_top(center, radius, turn);
        if turn < 1.0 {
            painter.line(points, stroke);
        } else {
            points.pop();
            painter.add(egui::Shape::closed_line(points, stroke));
        }
    };
    arc(1.0, TRACK_WIDTH + 2.0 * EDGE_WIDTH, BAND_EDGE);
    arc(1.0, TRACK_WIDTH, BAND_TRACK);
    if water <= 0.0 {
        return;
    }
    let turn = if water >= 0.995 { 1.0 } else { water };
    arc(turn, BAND_WIDTH + 2.0 * EDGE_WIDTH, BAND_EDGE);
    arc(turn, BAND_WIDTH, filling.color);
    if let Some(core) = filling.core {
        arc(turn, CLEAR_WATER_CORE_WIDTH, core);
    }
    if turn < 1.0 {
        for end in [0.0, turn] {
            let across = [-0.5, 0.5].map(|side| on_circle(center, radius + side * BAND_WIDTH, end));
            painter.line_segment(across, (EDGE_WIDTH, BAND_END));
        }
    }
}

fn arc_from_top(center: egui::Pos2, radius: f32, turn: f32) -> Vec<egui::Pos2> {
    let segments = (radius * TAU * turn / 3.0).ceil().max(2.0) as usize;
    (0..=segments)
        .map(|i| on_circle(center, radius, turn * i as f32 / segments as f32))
        .collect()
}

fn on_circle(center: egui::Pos2, radius: f32, turn: f32) -> egui::Pos2 {
    center + radius * egui::Vec2::angled(turn * TAU - FRAC_PI_2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn band_stays_outside_brush_and_readable_when_thin() {
        assert_eq!(band_radius(1.5), BAND_MIN_RADIUS);
        assert!(band_radius(80.0) - BAND_WIDTH / 2.0 > 80.0);
    }

    #[test]
    fn band_moves_inside_huge_brush() {
        for brush in [95.0, 104.0, 256.0, 2000.0] {
            let band = band_radius(brush);
            assert!(band <= BAND_MAX_RADIUS && band + BAND_WIDTH / 2.0 < brush);
        }
    }

    #[test]
    fn arc_runs_clockwise_from_top() {
        let arc = arc_from_top(egui::Pos2::ZERO, 10.0, 0.25);
        let (first, last) = (arc[0], arc[arc.len() - 1]);
        assert!(first.distance(egui::pos2(0.0, -10.0)) < 0.01, "{first:?}");
        assert!(last.distance(egui::pos2(10.0, 0.0)) < 0.01, "{last:?}");
    }
}
