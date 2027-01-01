use crate::PaintApp;
use crate::callback::DrawCallback;
use crate::input::{PointerEvent, PointerPhase, PointerSource};
use crate::keys;
use ::brush::Splat;
use ::clock::water_level::shown_percent;
use ::tool::WetTool;
use eframe::egui;
use eframe::egui_wgpu;
use keymap::Action;
use studio::Surface;

impl PaintApp {
    #[expect(clippy::too_many_lines)]
    pub(crate) fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size();
        let canvas = egui::vec2(
            self.studio.canvas_spec().width as f32,
            self.studio.canvas_spec().height as f32,
        );
        let fit = (available / canvas).min_elem();
        let size = canvas * fit.max(64.0 / canvas.min_elem());
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::drag());
        self.line_select_keys(ui.ctx());
        let select_target = self.select_target();
        let drags_brush = select_target.is_none() && !self.flooding();
        // 画面のテストもこの名前でキャンバスの位置を引く
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "キャンバス"));

        // 回転は離散させたいので MouseWheel イベント(未平滑)で拾う
        let typing = ui.ctx().egui_wants_keyboard_input();
        let (
            scroll_y,
            wheel_notch,
            rotate_mods,
            resize_mods,
            snap_mods,
            space,
            middle_down,
            primary_down,
            ptr_delta,
            hover,
        ) = ui.input(|i| {
            let wheel_notch: f32 = i
                .events
                .iter()
                .filter_map(|e| {
                    if let egui::Event::MouseWheel { delta, .. } = e {
                        Some(delta.y)
                    } else {
                        None
                    }
                })
                .sum();
            (
                i.smooth_scroll_delta.y,
                wheel_notch,
                keys::mouse_mods(i.modifiers, Action::RotateView),
                keys::mouse_mods(i.modifiers, Action::ResizeBrush),
                keys::mouse_mods(i.modifiers, Action::SnapRotate),
                keys::held(i, Action::Pan),
                i.pointer.middle_down(),
                i.pointer.primary_down(),
                i.pointer.delta(),
                i.pointer.hover_pos(),
            )
        });
        // モーダルの一覧を送るホイールで、裏のキャンバスを拡大しない
        let over_canvas = !self.modal_open() && hover.is_some_and(|p| rect.contains(p));
        if over_canvas && rotate_mods && wheel_notch != 0.0 {
            self.view
                .rotate_by(-wheel_notch.signum() * canvas::ROTATE_STEP);
        } else if over_canvas
            && scroll_y != 0.0
            && let Some(cursor) = hover
        {
            let at = crate::screen_uv(cursor, rect);
            if !self.zoom_held_at_fit {
                self.zoom_held_at_fit = self
                    .view
                    .zoom_at(geom::vec2(at.x, at.y), (scroll_y * 0.0015).exp());
            }
        }
        if scroll_y == 0.0 {
            self.zoom_held_at_fit = false;
        }
        let space_hold = space && !typing;
        let panning = (middle_down || (space_hold && primary_down)) && over_canvas;
        if panning {
            let d = ptr_delta / rect.size().max(egui::vec2(1.0, 1.0));
            self.view.pan(geom::vec2(d.x, d.y));
        }
        let panning = panning || (space_hold && over_canvas);

        // px/scale で加算すると、リングの縁がカーソルに追従し、拡大率に依らず一定の手応えになる
        let resizing = resize_mods && primary_down && over_canvas && drags_brush;
        if resizing && ptr_delta.x != 0.0 {
            let scale = rect.width() / self.studio.canvas_spec().width as f32 * self.view.zoom();
            self.adjust_active_radius(ptr_delta.x / scale.max(1e-3));
        }

        if crate::takes_input(ui.ctx()) {
            self.canvas_input(ui, &response, panning, resizing, snap_mods);
        }
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            DrawCallback(self.studio.surface(Surface::Canvas).clone()),
        ));
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            (1.0, ui.visuals().weak_text_color()),
            egui::StrokeKind::Outside,
        );

        self.draw_lasso(ui, rect);
        self.draw_line_select(ui, rect);
        self.line_select_bar(ui, rect);
        if select_target.is_some()
            && over_canvas
            && !panning
            && let Some(pos) = hover
        {
            ui.ctx().set_cursor_icon(self.line_select_cursor(pos, rect));
        }
        if self.flooding() && over_canvas && !panning {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        let sizing = self.sizing_from_quick_bar(ui.ctx());
        let cursor = if sizing { Some(rect.center()) } else { hover };
        let show_cursor = (over_canvas || sizing)
            && drags_brush
            && (resizing
                || sizing
                || (!panning
                    && self.palette_ui.eyedropper.is_none()
                    && !self.studio.tools().drawing_locked()));
        if show_cursor && let Some(pos) = cursor {
            let base = self.active_base_radius();
            let scale = rect.width() / self.studio.canvas_spec().width as f32 * self.view.zoom();
            let r = (base * scale).max(1.5);
            let painter = ui.painter();
            let outer = self.draw_brush_cursor(painter, pos, r);
            if resizing || sizing {
                let text = super::quick_bar::radius_label(base);
                let anchor = pos + egui::vec2(outer + 8.0, 0.0);
                let font = egui::FontId::proportional(13.0);
                for (off, col) in [
                    (egui::vec2(1.0, 1.0), egui::Color32::from_black_alpha(180)),
                    (egui::Vec2::ZERO, egui::Color32::WHITE),
                ] {
                    painter.text(
                        anchor + off,
                        egui::Align2::LEFT_CENTER,
                        &text,
                        font.clone(),
                        col,
                    );
                }
            }
        }

        if let Some(text) = self.time_and_water_badge() {
            let painter = ui.painter();
            let galley = painter.layout_no_wrap(
                text,
                egui::FontId::proportional(15.0),
                egui::Color32::WHITE,
            );
            let pad = egui::vec2(8.0, 4.0);
            let badge = egui::Rect::from_min_size(
                rect.left_top() + egui::vec2(8.0, 8.0),
                galley.size() + pad * 2.0,
            );
            painter.rect_filled(badge, 4.0, egui::Color32::from_black_alpha(170));
            painter.galley(badge.min + pad, galley, egui::Color32::WHITE);
        }
    }

    pub(crate) fn time_and_water_badge(&self) -> Option<String> {
        let highest = self.studio.highest_wetness().map(shown_percent);
        let mut parts = Vec::new();
        if self.fast_forward {
            parts.push(if self.studio.fast_forward_to().is_some() {
                "⏩ 早送り".to_owned()
            } else {
                format!("⏩ 早送り ×{}", ::clock::FAST_FORWARD_SPEED)
            });
        }
        match (highest, self.studio.fast_forward_to()) {
            (Some(now), Some(level)) => {
                parts.push(format!("水位 {now}% → {}%", level.percent()));
            }
            (None, Some(level)) => parts.push(format!("水位 → {}%", level.percent())),
            (Some(now), None) => parts.push(format!("水位 最高 {now}%")),
            (None, None) => {}
        }
        (!parts.is_empty()).then(|| parts.join("  "))
    }

    fn canvas_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        panning: bool,
        resizing: bool,
        snap_mods: bool,
    ) {
        let rect = response.rect;
        let hover = ui.input(|i| i.pointer.hover_pos());
        let select_target = self.select_target();
        // egui-winit は Touch からポインタもエミュレートするため、両方を処理すると二重ストロークになる
        let pen_events = self.pen.poll(response);
        let events = if self.pen.is_active() || !pen_events.is_empty() {
            pen_events
        } else {
            self.mouse.poll(response)
        };
        let pressed_paper = ui.input(|i| i.pointer.primary_pressed())
            && response.hover_pos().is_some_and(|p| rect.contains(p));
        let pressed = pressed_paper || events.iter().any(|e| e.phase == PointerPhase::Down);

        let mut splats: Vec<Splat> = Vec::new();
        // Up を取りこぼすと painting が立ちっぱなしになり、置いたままの色水が出続け、線画は履歴に載らない
        let drawing = self.palette_ui.eyedropper.is_none()
            && !self.studio.tools().drawing_locked()
            && !panning
            && !resizing;
        if !drawing || select_target.is_some() || self.flooding() {
            self.outside_paper = None;
        }
        if !drawing {
            self.studio.cancel_lasso();
        }
        if !drawing && self.studio.is_painting() {
            let up = PointerEvent {
                phase: PointerPhase::Up,
                pos: hover.unwrap_or(rect.center()),
                pressure: 1.0,
            };
            self.apply_pointer_events(&[up], rect, &mut splats);
        }
        if pressed && self.popup_was_open {
            egui::Popup::close_all(ui.ctx());
        } else if let Some(target) = self.palette_ui.eyedropper {
            if pressed_paper && let Some(pos) = response.hover_pos() {
                self.palette_ui.eyedropper = None;
                let switch = ui.input(|i| keys::mouse_mods(i.modifiers, Action::SwitchColor));
                self.pick(target, Surface::Canvas, pos, rect, switch);
            }
        } else if self.studio.tools().drawing_locked() {
            if pressed_paper {
                self.usage_refused(usage::Refusal::DriedLayer);
                self.status_msg = Some("乾いた層には描けません".to_owned());
            }
        } else if !panning && !resizing {
            match select_target {
                Some(target) => self.line_select_input(target, &events, rect, snap_mods),
                None if self.flooding() => self.lasso_input(&events, rect),
                None => {
                    self.apply_pointer_events(&events, rect, &mut splats);
                    self.hold_still(&mut splats);
                }
            }
        }

        let ticks = self.frame_ticks;

        if let Some(recorder) = &mut self.replay_ui.recorder {
            for _ in 0..ticks {
                recorder.tick();
            }
        }
        if let Some(capture) = &mut self.capture {
            for _ in 0..ticks {
                capture.tick();
            }
        }

        if let Some(player) = &mut self.replay_ui.player {
            let mut more = true;
            let before = splats.len();
            for _ in 0..ticks {
                more = player.advance(self.studio.params_mut(), &mut splats, &mut self.brush_frame);
                self.studio.follow_replay(player);
                if !more {
                    break;
                }
            }
            if splats.len() > before {
                self.studio.replay_painted();
            }
            if !more {
                self.stop_replay();
            }
        }

        // 補充の時間は、brush パスが走るフレームで前回からの経過をまとめて渡す
        if self.studio.params().tool == WetTool::Paint.gpu_id()
            && self.line_target().is_none()
            && !splats.is_empty()
        {
            self.brush_frame.dt = self.brush_clock.take();
        }

        self.studio.send_cues(ui.input(|i| i.stable_dt));

        self.main_frame = Some(gpu::Frame {
            params: *self.studio.params(),
            splats,
            sim_steps: self.frame_sim_steps,
            line_target: self.line_target(),
            view: self.view_uniform(),
            brush: std::mem::take(&mut self.brush_frame),
        });
    }

    pub(crate) fn error_overlay(&self, ui: &mut egui::Ui) {
        let Some(error) = self.studio.shader_error() else {
            return;
        };
        egui::Panel::bottom("shader_error")
            .frame(
                egui::Frame::default()
                    .fill(egui::Color32::from_rgb(60, 16, 16))
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ui, |ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(255, 140, 140),
                    "WGSL コンパイルエラー(直前の正常なシェーダーで継続中。保存し直すと再試行):",
                );
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(error)
                                    .monospace()
                                    .color(egui::Color32::WHITE),
                            )
                            .wrap(),
                        );
                    });
            });
    }
}
