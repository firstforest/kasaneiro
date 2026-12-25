//! 中央のキャンバス描画とシェーダーエラーのオーバーレイ。

use crate::callback::DrawCallback;
use crate::input::{PointerEvent, PointerPhase, PointerSource};
use crate::keys;
use crate::{PaintApp, Surface};
use ::brush::Splat;
use ::tool::WetTool;
use eframe::egui;
use eframe::egui_wgpu;
use keymap::Action;

impl PaintApp {
    #[expect(clippy::too_many_lines)]
    pub(crate) fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size();
        let canvas = egui::vec2(self.canvas.width as f32, self.canvas.height as f32);
        let fit = (available / canvas).min_elem();
        let size = canvas * fit.max(64.0 / canvas.min_elem());
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::drag());
        self.sync_line_select();
        self.line_select_keys(ui.ctx());
        let select_target = self.select_target();
        // e2e テストもこの名前でキャンバスの位置を引く
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "キャンバス"));

        // ポインタ状態はグローバル(ウィジェットの Sense に依らない)なので input から直接読む。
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
            // 上=時計回り / 下=反時計回り
            self.view
                .rotate_by(-wheel_notch.signum() * canvas::ROTATE_STEP);
        } else if over_canvas
            && scroll_y != 0.0
            && let Some(cursor) = hover
        {
            let at = crate::screen_uv(cursor, rect);
            self.view
                .zoom_at(geom::vec2(at.x, at.y), (scroll_y * 0.0015).exp());
        }
        // 実際の移動は zoom>1 か回転ありのときだけ(全体表示・無回転では窓を動かす余地がない)
        let space_hold = space && !typing;
        let panning = (middle_down || (space_hold && primary_down)) && over_canvas;
        if panning {
            let d = ptr_delta / rect.size().max(egui::vec2(1.0, 1.0));
            self.view.pan(geom::vec2(d.x, d.y));
        }
        let panning = panning || (space_hold && over_canvas);

        // 横ドラッグ量(画面px)を px/scale でテクセル半径へ加算すると、リングの縁がカーソルに
        // ぴたり追従し、拡大率やキャンバスの寸法に依らず一定の手応えになる
        let resizing = resize_mods && primary_down && over_canvas && select_target.is_none();
        if resizing && ptr_delta.x != 0.0 {
            let scale = rect.width() / self.canvas.width as f32 * self.view.zoom();
            self.adjust_active_radius(ptr_delta.x / scale.max(1e-3));
        }

        if crate::takes_input(ui.ctx()) {
            self.canvas_input(ui, &response, panning, resizing, snap_mods);
        }
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            DrawCallback(Surface::Canvas),
        ));
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            (1.0, ui.visuals().weak_text_color()),
            egui::StrokeKind::Outside,
        );

        self.draw_line_select(ui, rect);
        self.line_select_bar(ui, rect);
        if select_target.is_some()
            && over_canvas
            && !panning
            && let Some(pos) = hover
        {
            ui.ctx().set_cursor_icon(self.line_select_cursor(pos, rect));
        }

        // 半径はテクセル単位なので画面 px へ = ×(枠の幅/キャンバス幅)×zoom。
        // 明暗どちらの下地でも見えるよう黒→白の二重リングにする
        let show_cursor = over_canvas
            && select_target.is_none()
            && (resizing
                || (!panning && self.palette_ui.eyedropper.is_none() && !self.drawing_locked()));
        if show_cursor && let Some(pos) = hover {
            let base = self.active_base_radius();
            let scale = rect.width() / self.canvas.width as f32 * self.view.zoom();
            let r = (base * scale).max(1.5);
            let painter = ui.painter();
            painter.circle_stroke(pos, r + 0.5, (1.5, egui::Color32::from_black_alpha(140)));
            painter.circle_stroke(pos, r, (1.0, egui::Color32::from_white_alpha(210)));
            // 黒縁つき白文字で下地に依らず読める
            if resizing {
                let text = format!("{base:.0} px");
                let anchor = pos + egui::vec2(r + 8.0, 0.0);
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

        if self.fast_forward {
            let text = format!("⏩ 早送り ×{}", ::clock::FAST_FORWARD_SPEED);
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

    /// ポインタ・記録・再生から、このフレームで流す splat を組み立てる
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
        // ペンの接地中はマウスを無視する(egui-winit は Touch からポインタもエミュレートするため、
        // 両方を処理すると二重ストロークになる)
        let pen_events = self.pen.poll(response);
        let events = if self.pen.is_active() || !pen_events.is_empty() {
            pen_events
        } else {
            self.mouse.poll(response)
        };

        let mut splats: Vec<Splat> = Vec::new();
        // ストローク中にスポイト待機・乾燥レイヤー・パン・半径調整へ入ったらその場で Up 扱いにして
        // 確定する(Up を取りこぼすと painting が立ちっぱなしになり、置いたままの色水が出続け、
        // 線画は履歴に載らない)
        let drawing =
            self.palette_ui.eyedropper.is_none() && !self.drawing_locked() && !panning && !resizing;
        if !drawing && self.painting {
            let up = PointerEvent {
                phase: PointerPhase::Up,
                pos: hover.unwrap_or(rect.center()),
                pressure: 1.0,
            };
            self.apply_pointer_events(&[up], rect, &mut splats);
        }
        if let Some(target) = self.palette_ui.eyedropper {
            let pressed = ui.input(|i| i.pointer.primary_pressed());
            if pressed
                && let Some(pos) = response.hover_pos()
                && rect.contains(pos)
            {
                self.palette_ui.eyedropper = None;
                let switch = ui.input(|i| keys::mouse_mods(i.modifiers, Action::SwitchColor));
                self.pick(target, Surface::Canvas, pos, rect, switch);
            }
        } else if self.drawing_locked() {
            let pressed = ui.input(|i| i.pointer.primary_pressed());
            if pressed && response.hover_pos().is_some_and(|p| rect.contains(p)) {
                self.usage_refused(usage::Refusal::DriedLayer);
                self.status_msg = Some("乾いた層には描けません".to_owned());
            }
        } else if !panning && !resizing {
            match select_target {
                Some(target) => self.line_select_input(target, &events, rect, snap_mods),
                None => {
                    self.apply_pointer_events(&events, rect, &mut splats);
                    self.hold_still(&mut splats);
                }
            }
        }

        let ticks = self.frame_ticks;

        // 記録は刻み基準(ストローク間の待ちも再現される)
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

        // 手描きと合流できる
        if let Some(player) = &mut self.replay_ui.player {
            let mut more = true;
            let before = splats.len();
            for _ in 0..ticks {
                more = player.advance(&mut self.params, &mut splats, &mut self.brush_frame);
                self.cues.follow(player, &self.palette);
                if !more {
                    break;
                }
            }
            if splats.len() > before {
                self.history.wet_painted_elsewhere();
            }
            if !more {
                self.stop_replay();
            }
        }

        // 腹から穂先へ補充する時間は、brush パスが走るフレームで前回からの経過をまとめて渡す
        if self.params.tool == WetTool::Paint.gpu_id()
            && self.line_target().is_none()
            && !splats.is_empty()
        {
            self.brush_frame.dt = self.brush_clock.take();
        }

        self.cues.tone(&self.brush_load, &self.palette);
        if let Some(canvas) = self
            .render_state
            .renderer
            .read()
            .callback_resources
            .get::<gpu::GpuCanvas>()
        {
            self.cues.layers(canvas.layers());
        }
        self.cues.send(ui.input(|i| i.stable_dt));

        self.main_frame = Some(gpu::Frame {
            params: self.params,
            splats,
            sim_steps: self.frame_sim_steps,
            line_target: self.line_target(),
            view: self.view_uniform(),
            brush: std::mem::take(&mut self.brush_frame),
        });
    }

    pub(crate) fn error_overlay(&self, ui: &mut egui::Ui) {
        let Some(error) = &self.shader_error else {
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
