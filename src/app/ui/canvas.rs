//! 中央のキャンバス描画(ポインタ入力の取り込み・記録再生の合流・シミュステップ数の決定)と
//! シェーダーエラーのオーバーレイ。

use crate::app::{PaintApp, Surface};
use crate::gpu::CanvasCallback;
use crate::input::{PointerEvent, PointerPhase, PointerSource};
use eframe::egui;
use eframe::egui_wgpu;
use paint_core::sim::Splat;
use paint_core::tool::WetTool;

impl PaintApp {
    pub(in crate::app) fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        // キャンバスの縦横比を保ったまま利用可能領域に収まる最大の枠を中央に置く
        let available = ui.available_size();
        let canvas = egui::vec2(self.canvas.width as f32, self.canvas.height as f32);
        let fit = (available / canvas).min_elem();
        let size = canvas * fit.max(64.0 / canvas.min_elem());
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::drag());
        // 範囲選択: 別のツール・レイヤーへ移っていたら確定して外す。Enter / Esc は確定 / 取り消し
        self.sync_line_select();
        self.line_select_keys(ui.ctx());
        let select_target = self.select_target();
        // 支援技術向けの名前(e2e テストもこの名前でキャンバスの位置を引く)
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "キャンバス"));

        // M6: パン/ズーム/回転。ホイール=カーソル中心に拡大、Shift+ホイール=15°ずつ回転、
        // 中ボタン or スペース+左ドラッグ=パン。ポインタ状態はグローバル(ウィジェットの Sense に
        // 依らない)なので input から直接読む。回転は離散させたいので MouseWheel イベント(未平滑)で拾う
        // 名前入力欄などにフォーカス中はスペースを奪わない
        let typing = ui.ctx().egui_wants_keyboard_input();
        let (
            scroll_y,
            wheel_notch,
            shift,
            ctrl,
            alt,
            space,
            middle_down,
            primary_down,
            ptr_delta,
            hover,
        ) = ui.input(|i| {
            let wheel_notch: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum();
            (
                i.smooth_scroll_delta.y,
                wheel_notch,
                i.modifiers.shift,
                i.modifiers.ctrl,
                i.modifiers.alt,
                i.key_down(egui::Key::Space),
                i.pointer.middle_down(),
                i.pointer.primary_down(),
                i.pointer.delta(),
                i.pointer.hover_pos(),
            )
        });
        let over_canvas = hover.is_some_and(|p| rect.contains(p));
        if over_canvas && shift && wheel_notch != 0.0 {
            // Shift+ホイール: 1ノッチ 15°(上=時計回り / 下=反時計回り)
            self.rotate_view(-wheel_notch.signum() * crate::app::VIEW_ROTATE_STEP);
        } else if over_canvas
            && scroll_y != 0.0
            && let Some(cursor) = hover
        {
            // ホイール量を対数スケールで拡大率に。上スクロール=拡大 / 下=縮小
            self.zoom_at(cursor, rect, (scroll_y * 0.0015).exp());
        }
        // パン: 中ボタンドラッグ、または スペース押下中の左ドラッグ(いずれもキャンバス上)。
        // スペース押下中は「パン意図」とみなし描画を抑止する(下の apply_pointer_events を飛ばす)。
        // 実際の移動は zoom>1 か回転ありのときだけ(全体表示・無回転では窓を動かす余地がない)
        let space_hold = space && !typing;
        let panning = (middle_down || (space_hold && primary_down)) && over_canvas;
        let can_move = self.view_zoom > 1.0 || self.view_angle != 0.0;
        if panning && can_move {
            let span = 1.0 / self.view_zoom;
            // 画面ドラッグと逆にキャンバス中心を動かす(回転込みで写す)
            let d = ptr_delta / rect.size().max(egui::vec2(1.0, 1.0));
            self.view_center -= self.view_rotate(d) * span;
            self.clamp_view();
        }
        // スペース押下中(左ドラッグでのパン意図)は描画を抑止する
        let panning = panning || (space_hold && over_canvas);

        // F18: Ctrl+Alt+左ドラッグでブラシ半径を変える(描く前でも最中でも太さを即調整できる)。
        // 横ドラッグ量(画面px)を現ツール半径(テクセル)へ加算する。画面px = テクセル×scale なので
        // px/scale 加算にすると「リングの縁がカーソルにぴたり追従」= 拡大率やキャンバスの寸法に依らず
        // 一定の手応えになる。このジェスチャ中は描画を抑止し、リングと数値でサイズを見せる
        let resizing = ctrl && alt && primary_down && over_canvas && select_target.is_none();
        if resizing && ptr_delta.x != 0.0 {
            let scale = rect.width() / self.canvas.width as f32 * self.view_zoom;
            self.adjust_active_radius(ptr_delta.x / scale.max(1e-3));
        }

        // M1.5: ペン(egui Touch、筆圧付き)を優先し、接地中はマウスを無視する
        // (egui-winit は Touch からポインタもエミュレートするため、両方を処理すると
        // 二重ストロークになる)
        let pen_events = self.pen.poll(&response);
        let events = if self.pen.is_active() || !pen_events.is_empty() {
            pen_events
        } else {
            self.mouse.poll(&response)
        };

        let mut splats: Vec<Splat> = Vec::new();
        // スポイト待機・乾燥レイヤー・パン・半径調整の間はポインタ入力をストロークへ流さない。
        // ストローク中にこれらへ入ったらその場で Up 扱いにして確定する(Up を取りこぼすと
        // painting が立ちっぱなしになり、置いたままの色水が出続け、線画は履歴に載らない)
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
        // スポイト待機中はクリックで拾うだけで、描画・記録はしない
        if let Some(target) = self.palette_ui.eyedropper {
            let pressed = ui.input(|i| i.pointer.primary_pressed());
            if pressed
                && let Some(pos) = response.hover_pos()
                && rect.contains(pos)
            {
                self.palette_ui.eyedropper = None;
                self.pick(target, Surface::Canvas, pos, rect);
            }
        } else if self.drawing_locked() {
            // 乾燥レイヤー選択中は描画不可(焼き込みは一方通行)。クリックされたら案内を出す
            let pressed = ui.input(|i| i.pointer.primary_pressed());
            if pressed && hover.is_some_and(|p| rect.contains(p)) {
                self.status_msg = Some(
                    "乾燥レイヤーは編集できません。右のレイヤーパネルで描くレイヤー(水彩・線画)を選択してください"
                        .to_owned(),
                );
            }
        } else if !panning && !resizing {
            // M6: パン中(中ボタンドラッグ)は描画イベントを流さない(ビュー操作専念)。
            // F18: Ctrl+Alt+ドラッグでの半径調整中も同様に描かない
            match select_target {
                // 範囲選択ツールは描かず、選択と変形だけを行う
                Some(target) => self.line_select_input(target, &events, rect, shift),
                None => {
                    self.apply_pointer_events(&events, rect, &mut splats);
                    // 塗る筆を置いたまま動かないフレームでも、筆と紙の受け渡しを続ける(色水が流れ出続ける)
                    self.hold_still(&mut splats);
                }
            }
        }

        let ticks = self.frame_ticks;

        // H5: 記録は刻み基準(ストローク間の待ちも再現される)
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

        // H5: 再生中は記録済みポインタ入力を同じテンポで流し込む(手描きと合流可)
        if let Some(player) = &mut self.replay_ui.player {
            let mut more = true;
            for _ in 0..ticks {
                more = player.advance(&mut self.params, &mut splats, &mut self.brush_frame);
                if !more {
                    break;
                }
            }
            if !more {
                self.stop_replay();
            }
        }

        // 腹から穂先へ補充する時間: brush パスが走る(塗るツールで流体へ splat を流す)フレームで
        // 前回からの経過をまとめて渡す
        if self.params.tool == WetTool::Paint.gpu_id()
            && self.line_target().is_none()
            && !splats.is_empty()
        {
            self.brush_frame.dt = self.brush_clock.take();
        }

        let sim_steps = self.frame_sim_steps;

        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            CanvasCallback {
                params: self.params,
                splats,
                sim_steps,
                line_target: self.line_target(),
                view: self.view_uniform(),
                brush: std::mem::take(&mut self.brush_frame),
            },
        ));
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            (1.0, ui.visuals().weak_text_color()),
            egui::StrokeKind::Outside,
        );

        // 範囲選択の枠とハンドル、確定・取り消しのボタン、つかめる所に応じたカーソル
        self.draw_line_select(ui, rect);
        self.line_select_bar(ui, rect);
        if select_target.is_some()
            && over_canvas
            && !panning
            && let Some(pos) = hover
        {
            ui.ctx().set_cursor_icon(self.line_select_cursor(pos, rect));
        }

        // F18: ブラシサイズのカーソルリング。カーソル位置に実際の描画半径の輪郭を重ね、
        // 「今どのくらいの太さで描くか」を描く前・描いてる最中に見えるようにする。
        // 半径はテクセル単位(active_base_radius)なので画面 px へ = ×(枠の幅/キャンバス幅)×zoom。
        // 明暗どちらの下地でも見えるよう黒→白の二重リングにする。パン中・スポイト待機・
        // 乾燥レイヤー(描画不可)・範囲選択(描かない)では出さない
        let show_cursor = over_canvas
            && select_target.is_none()
            && (resizing
                || (!panning && self.palette_ui.eyedropper.is_none() && !self.drawing_locked()));
        if show_cursor && let Some(pos) = hover {
            let base = self.active_base_radius();
            let scale = rect.width() / self.canvas.width as f32 * self.view_zoom;
            let r = (base * scale).max(1.5);
            let painter = ui.painter();
            painter.circle_stroke(pos, r + 0.5, (1.5, egui::Color32::from_black_alpha(140)));
            painter.circle_stroke(pos, r, (1.0, egui::Color32::from_white_alpha(210)));
            // F18: サイズ調整中は現在の半径(px)をリングの右に出す(黒縁つき白文字で下地に依らず読める)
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

        // 早送り中(F を押している間)は枠の左上に札を出す。時間が速まっていることを描きながら見失わないように
        if self.fast_forward {
            let text = format!("⏩ 早送り ×{}", paint_core::clock::FAST_FORWARD_SPEED);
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

        // F15: 初回ガイド。まだ一度も描いていない間だけ、空キャンバス中央に淡いヒントを出す。
        // 最初の一筆・作品の読込・再生開始(has_painted)で消える。開発機能・描画には一切影響しない
        if !self.has_painted {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "色を押して筆に取り、ドラッグで描いてみましょう",
                egui::FontId::proportional(20.0),
                egui::Color32::from_rgba_unmultiplied(90, 90, 90, 150),
            );
        }
    }

    pub(in crate::app) fn error_overlay(&self, ui: &mut egui::Ui) {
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
