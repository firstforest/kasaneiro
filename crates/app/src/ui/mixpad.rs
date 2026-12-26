//! 混色皿: 右パネルの小さな湿レイヤー([`Surface::MixPad`])。筆の中身のバッファは本体と
//! 共有しているので、皿で塗れば筆が減り、皿の色水を吸えば筆にその色が入る。
//!
//! 本体のキャンバスと違い、ストロークは記録(ストローク記録・解析用キャプチャ)にも Undo にも載せない。
//! 皿は拡大・回転せず、1 テクセル = 皿の幅 / [`MIX_CANVAS_SIZE`] の画面 px で写す。

use crate::callback::DrawCallback;
use crate::input::{PointerEvent, PointerPhase, PointerSource};
use crate::{PaintApp, mixpad_texel};
use ::brush::Splat;
use ::brush::load::BrushFrame;
use ::tool::{Tool, WetTool};
use eframe::egui;
use eframe::egui_wgpu;
use gpu::{Frame, MIX_CANVAS_SIZE, ViewUniform};
use studio::Surface;

impl PaintApp {
    /// 折りたたむと皿は描かれず、皿の時間(乾き・にじみ)も止まる
    pub(crate) fn mixpad_panel(&mut self, ui: &mut egui::Ui) {
        let shown = egui::CollapsingHeader::new("混色皿")
            .default_open(true)
            .show(ui, |ui| self.mixpad_body(ui));
        if shown.body_returned.is_none() {
            self.end_mixpad_stroke();
        }
    }

    fn mixpad_body(&mut self, ui: &mut egui::Ui) {
        if ui.small_button("皿を洗う").clicked() {
            self.end_mixpad_stroke();
            self.studio.clear_mixpad();
        }
        let side = ui.available_width().clamp(64.0, MIX_CANVAS_SIZE as f32);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::drag());
        // e2e テストもこの名前で皿の位置を引く
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "混色皿の紙"));

        if crate::takes_input(ui.ctx()) {
            self.mixpad_input(ui, &response);
        }
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            DrawCallback(self.studio.surface(Surface::MixPad).clone()),
        ));
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            (1.0, ui.visuals().weak_text_color()),
            egui::StrokeKind::Outside,
        );

        let hover = response.hover_pos().filter(|p| rect.contains(*p));
        if let Some(pos) = hover
            && self.palette_ui.eyedropper.is_none()
            && self.studio.tools().tool().wet().is_some()
        {
            let scale = rect.width() / MIX_CANVAS_SIZE as f32;
            let r = (self.studio.params().brush_radius * scale).max(1.5);
            let painter = ui.painter().with_clip_rect(rect);
            painter.circle_stroke(pos, r + 0.5, (1.5, egui::Color32::from_black_alpha(140)));
            painter.circle_stroke(pos, r, (1.0, egui::Color32::from_white_alpha(210)));
        }
    }

    fn mixpad_input(&mut self, ui: &egui::Ui, response: &egui::Response) {
        let rect = response.rect;
        let pen_events = self.mixpad.pen.poll(response);
        let events = if self.mixpad.pen.is_active() || !pen_events.is_empty() {
            pen_events
        } else {
            self.mixpad.mouse.poll(response)
        };
        let hover = response.hover_pos().filter(|p| rect.contains(*p));

        let paint = self.studio.tools().tool() == Tool::Wet(WetTool::Paint);
        let mut splats: Vec<Splat> = Vec::new();
        let mut brush = BrushFrame::default();
        if let Some(target) = self.palette_ui.eyedropper {
            self.end_mixpad_stroke();
            if ui.input(|i| i.pointer.primary_pressed())
                && let Some(pos) = hover
            {
                self.palette_ui.eyedropper = None;
                let switch =
                    ui.input(|i| crate::keys::mouse_mods(i.modifiers, keymap::Action::SwitchColor));
                self.pick(target, Surface::MixPad, pos, rect, switch);
            }
        } else if self.studio.tools().tool().wet().is_some() && !self.studio.is_painting() {
            self.mixpad_pointer_events(&events, rect, &mut splats, &mut brush);
            // 本体の hold_still と同じ
            if self.mixpad.painting && paint && splats.is_empty() {
                self.mixpad
                    .stroke
                    .hold_still(self.studio.params(), &mut brush, &mut splats);
            }
        } else {
            self.end_mixpad_stroke();
        }

        if paint && !splats.is_empty() {
            brush.dt = self.brush_clock.take();
        }
        self.mixpad_frame = Some(Frame {
            params: *self.studio.params(),
            splats,
            sim_steps: self.frame_sim_steps,
            line_target: None,
            view: ViewUniform::default(),
            brush,
        });
    }

    fn mixpad_pointer_events(
        &mut self,
        events: &[PointerEvent],
        rect: egui::Rect,
        splats: &mut Vec<Splat>,
        brush: &mut BrushFrame,
    ) {
        for ev in events {
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    self.mixpad.painting = true;
                    self.mixpad.stroke.begin();
                    self.studio.begin_mixpad_stroke();
                    log::debug!("混色皿: ストローク開始 {:?}", self.studio.tools().tool());
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    self.end_mixpad_stroke();
                    continue;
                }
            }
            if !self.mixpad.painting {
                continue;
            }
            let px = mixpad_texel(ev.pos, rect);
            let paint = self.studio.tools().tool() == Tool::Wet(WetTool::Paint);
            self.mixpad.stroke.push(
                [px.x, px.y],
                ev.pressure,
                self.studio.params(),
                paint.then_some(&mut *brush),
                splats,
            );
        }
    }

    pub(crate) fn end_mixpad_stroke(&mut self) {
        if self.mixpad.painting {
            log::debug!("混色皿: ストローク終了");
        }
        self.mixpad.painting = false;
        self.mixpad.stroke.end();
    }
}
