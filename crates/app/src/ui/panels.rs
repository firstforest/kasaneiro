//! ストローク記録再生・シェーダー状態・操作結果表示・ビューのパネル。

use crate::PaintApp;
use crate::ui::{confirm_modal, name_button, ok_color};
use ::replay::{Recorder, Recording};
use eframe::egui;
use video::{self, VideoJob, VideoSettings};

impl PaintApp {
    /// 左パネルのスクロール外・常時可視の位置で呼び、どの操作の結果も同じ場所に出す
    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        if let Some(msg) = &self.status_msg {
            ui.add_space(2.0);
            ui.add(egui::Label::new(msg.clone()).wrap());
            ui.add_space(2.0);
        }
        self.video_progress(ui);
    }

    /// パネルを隠している間の知らせ。場所を取るとキャンバスの大きさが変わって次の一筆の狙いがずれるので、重ねて出す
    pub(crate) fn status_overlay(&mut self, ctx: &egui::Context) {
        let exporting = self.replay_ui.video.is_some();
        if self.status_msg.is_none() && !exporting {
            return;
        }
        egui::Area::new(egui::Id::new("status_overlay"))
            .order(egui::Order::Middle)
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8.0, -8.0))
            // 押すものがなければ、下の紙にそのまま描ける
            .interactable(exporting)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(420.0);
                    self.status_bar(ui);
                });
            });
    }

    /// 紙に触れたら、重ねて出している知らせを消す
    pub(crate) fn dismiss_status_overlay(&mut self) {
        if self.panels_hidden {
            self.status_msg = None;
        }
    }

    /// 走っている動画の書き出しの進み具合と取り消し
    fn video_progress(&mut self, ui: &mut egui::Ui) {
        let Some(job) = &self.replay_ui.video else {
            return;
        };
        ui.horizontal(|ui| {
            let done = job.done().min(job.total);
            ui.add(
                egui::ProgressBar::new(done as f32 / job.total.max(1) as f32)
                    .desired_width(150.0)
                    .text(format!(
                        "{} {:.0}%",
                        job.name,
                        done as f32 / job.total.max(1) as f32 * 100.0
                    )),
            );
            if ui.button("取り消し").clicked() {
                job.cancel();
            }
        });
        ui.add_space(2.0);
    }

    /// 保存には記録時のパレット(現行パレット)を添える
    fn save_strokes(&mut self, name: &str) {
        let Some(recording) = &self.replay_ui.pending_recording else {
            return;
        };
        match store::strokes::save(name, recording, self.studio.palette()) {
            Ok(path) => {
                self.replay_ui.store.error = None;
                self.replay_ui.store.list = store::strokes::list();
                self.status_msg = Some(format!("保存: {}", path.display()));
            }
            Err(e) => self.replay_ui.store.error = Some(e),
        }
    }

    pub(crate) fn stroke_overwrite_modal(&mut self, ctx: &egui::Context) {
        let Some(name) = self.replay_ui.pending_name.clone() else {
            self.file_modal = None;
            return;
        };
        let text = format!("ストローク記録「{name}」は既にあります。いまの記録で上書きしますか?");
        if let Some(ok) = confirm_modal(ctx, "stroke_overwrite", "上書き保存", &text, "上書きする")
        {
            self.replay_ui.pending_name = None;
            self.file_modal = None;
            if ok {
                self.save_strokes(&name);
            }
        }
    }

    pub(crate) fn replay_panel(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading("ストローク記録・再生 (H5)");
        ui.horizontal(|ui| {
            match &self.replay_ui.recorder {
                None => {
                    if ui.button("⏺ 記録開始").clicked() {
                        self.replay_ui.recorder = Some(Recorder::new());
                        self.replay_ui.pending_recording = None;
                    }
                }
                Some(_) => {
                    if ui.button("⏹ 記録停止").clicked() {
                        let recording = self.replay_ui.recorder.take().unwrap().finish();
                        if recording.is_empty() {
                            self.status_msg = Some("ストロークが記録されていません".to_owned());
                        } else {
                            self.replay_ui.pending_recording = Some(recording);
                        }
                    }
                    ui.colored_label(ui.visuals().error_fg_color, "記録中…");
                }
            }
            if self.replay_ui.player.is_some() {
                if ui.button("■ 再生停止").clicked() {
                    self.stop_replay();
                }
                ui.colored_label(ok_color(ui), "再生中…");
            }
        });
        let mut replay_now: Option<(Recording, pigment::Palette)> = None;
        if let Some(recording) = self.replay_ui.pending_recording.clone() {
            let named = self
                .replay_ui
                .store
                .name_row(ui, "ストローク名", store::strokes::list);
            if let Some(name) = named {
                if store::strokes::list().contains(&name) {
                    self.replay_ui.pending_name = Some(name);
                    self.file_modal = Some(crate::FileModal::StrokeOverwrite);
                } else {
                    self.save_strokes(&name);
                }
            }
            if ui.button("試し再生").clicked() {
                replay_now = Some((recording, self.studio.palette().clone()));
            }
        }
        let mut video_name: Option<String> = None;
        let exporting = self.replay_ui.video.is_some();
        for name in &self.replay_ui.store.list {
            ui.horizontal(|ui| {
                let play = ui.button("▶ 再生");
                name_button(&play, &format!("再生: {name}"));
                if play.clicked() {
                    match store::strokes::load(name) {
                        Ok(stored) => replay_now = Some((stored.recording, stored.palette)),
                        Err(e) => self.status_msg = Some(e),
                    }
                }
                let export = ui
                    .add_enabled(!exporting, egui::Button::new("🎬 動画"))
                    .on_hover_text("MP4 に書き出す");
                name_button(&export, &format!("動画に書き出す: {name}"));
                if export.clicked() {
                    video_name = Some(name.clone());
                }
                ui.label(name);
            });
        }
        if let Some((recording, palette)) = replay_now {
            if self.studio.has_picture() {
                self.replay_ui.pending_replay = Some((recording, palette));
                self.file_modal = Some(crate::FileModal::Replay);
            } else {
                self.start_replay(recording, palette);
            }
        }
        if let Some(name) = video_name {
            self.start_video_export(name);
        }
    }

    /// キャンバスの寸法・パラメータは今の値、パレットは記録時のもの(画面の再生と同じ条件)。
    /// 書き出しは別スレッドの別キャンバスで行う
    fn start_video_export(&mut self, name: String) {
        let stored = match store::strokes::load(&name) {
            Ok(s) => s,
            Err(e) => {
                self.status_msg = Some(e);
                return;
            }
        };
        let settings = VideoSettings {
            canvas: self.studio.canvas_spec(),
            params: *self.studio.params(),
            steps_per_frame: self.steps_per_tick,
            fps: video::VIDEO_FPS,
            tail_frames: video::TAIL_FRAMES,
        };
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let path = video::videos_dir().join(format!("{stamp}_{name}.mp4"));
        self.replay_ui.video = Some(VideoJob::spawn(
            self.render_state.device.clone(),
            self.render_state.queue.clone(),
            name,
            stored.recording,
            stored.palette,
            settings,
            path,
        ));
    }

    /// 開発モードでパネルを閉じていても拾えるよう、毎フレーム ui() から呼ぶ
    pub(crate) fn poll_video_export(&mut self) {
        let Some(job) = &mut self.replay_ui.video else {
            return;
        };
        if let Some(result) = job.poll() {
            self.status_msg = Some(match result {
                Ok(path) => format!("動画を保存: {}", path.display()),
                Err(e) => e,
            });
            self.replay_ui.video = None;
        }
    }

    /// 描いている途中で全体を見られるよう、右パネルのスクロール域の外に置く。
    /// 拡大/パンの実操作はキャンバス上のホイール・中ボタンドラッグで行う(canvas.rs)
    pub(crate) fn view_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(format!("拡大 {:.0}%", self.view.zoom() * 100.0));
            let moved = self.view.is_moved();
            if ui
                .add_enabled(moved, egui::Button::new("全体表示に戻す"))
                .on_hover_text(keymap::binding(keymap::Action::ResetView).chords[0].label())
                .clicked()
            {
                self.view.reset();
            }
        });
        egui::CollapsingHeader::new("回転")
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut deg = self.view.angle().to_degrees();
                    if ui
                        .add(egui::Slider::new(&mut deg, -180.0..=180.0).suffix("°"))
                        .changed()
                    {
                        self.view.set_angle(deg.to_radians());
                    }
                    if ui.button("−15°").clicked() {
                        self.view.rotate_by(-canvas::ROTATE_STEP);
                    }
                    if ui.button("+15°").clicked() {
                        self.view.rotate_by(canvas::ROTATE_STEP);
                    }
                    if ui.button("0°").clicked() {
                        self.view.set_angle(0.0);
                    }
                });
            });
    }

    pub(crate) fn shader_status(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading("シェーダー(開発)");
        if gpu::hot_reload::EMBEDDED_SHADERS {
            ui.label("埋め込みシェーダー使用中(ホットリロード無効)");
        } else {
            ui.label(format!(
                "{} を監視中",
                store::assets::shader_dir().display()
            ));
        }
        match self.studio.shader_error() {
            None => {
                ui.colored_label(ok_color(ui), "コンパイル OK");
            }
            Some(_) => {
                ui.colored_label(ui.visuals().error_fg_color, "コンパイルエラー");
            }
        }
    }
}
