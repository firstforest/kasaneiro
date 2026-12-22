//! ストローク記録再生・シェーダー状態・操作結果表示・ビューのパネル。

use crate::PaintApp;
use ::replay::{Recorder, Recording};
use eframe::egui;
use gpu::hot_reload::shader_dir;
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
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 80), "記録中…");
                }
            }
            if self.replay_ui.player.is_some() {
                if ui.button("■ 再生停止").clicked() {
                    self.stop_replay();
                }
                ui.colored_label(egui::Color32::from_rgb(64, 160, 64), "再生中…");
            }
        });
        // 保存には記録時のパレット(現行パレット)を添える
        let mut replay_now: Option<(Recording, pigment::Palette)> = None;
        if let Some(recording) = self.replay_ui.pending_recording.clone() {
            let palette = self.palette.clone();
            if let Some(status) = self.replay_ui.store.save_controls(
                ui,
                "ストローク名",
                |name| store::strokes::save(name, &recording, &palette),
                store::strokes::list,
            ) {
                self.status_msg = Some(status);
            }
            if ui.button("試し再生").clicked() {
                replay_now = Some((recording, self.palette.clone()));
            }
        }
        let mut video_name: Option<String> = None;
        let exporting = self.replay_ui.video.is_some();
        for name in &self.replay_ui.store.list {
            ui.horizontal(|ui| {
                if ui.button("▶ 再生").clicked() {
                    match store::strokes::load(name) {
                        Ok(stored) => replay_now = Some((stored.recording, stored.palette)),
                        Err(e) => self.status_msg = Some(e),
                    }
                }
                if ui
                    .add_enabled(!exporting, egui::Button::new("🎬 動画"))
                    .on_hover_text("記録を裏で再生して MP4 に書き出す(ffmpeg を使う)。いまのキャンバスは変えない")
                    .clicked()
                {
                    video_name = Some(name.clone());
                }
                ui.label(name);
            });
        }
        if let Some((recording, palette)) = replay_now {
            self.start_replay(recording, palette);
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
            canvas: self.canvas,
            params: self.params,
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

    /// 拡大/パンの実操作はキャンバス上のホイール・中ボタンドラッグで行う(canvas.rs)
    pub(crate) fn view_panel(&mut self, ui: &mut egui::Ui) {
        // 呼び出し側の直前に区切り線があるので、先頭の区切り線は付けない
        ui.add_space(4.0);
        ui.heading("表示(ズーム・回転)");
        ui.horizontal(|ui| {
            ui.label(format!("拡大 {:.0}%", self.view.zoom() * 100.0));
            let rotated = self.view.is_moved();
            if ui
                .add_enabled(rotated, egui::Button::new("全体表示に戻す"))
                .clicked()
            {
                self.view.reset();
            }
        });
        egui::CollapsingHeader::new("表示の詳細")
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("回転");
                    let mut deg = self.view.angle().to_degrees();
                    if ui
                        .add(egui::Slider::new(&mut deg, -180.0..=180.0).suffix("°"))
                        .changed()
                    {
                        self.view.set_angle(deg.to_radians());
                    }
                    if ui.small_button("−15°").clicked() {
                        self.view.rotate_by(-canvas::ROTATE_STEP);
                    }
                    if ui.small_button("+15°").clicked() {
                        self.view.rotate_by(canvas::ROTATE_STEP);
                    }
                    if ui.small_button("0°").clicked() {
                        self.view.set_angle(0.0);
                    }
                });
                ui.label(
                    egui::RichText::new(
                        "ホイール=拡大 / Shift+ホイール=15°回転 / 中ボタン・スペース+左ドラッグ=パン",
                    )
                    .weak()
                    .small(),
                );
            });
    }

    pub(crate) fn shader_status(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading("シェーダー(開発)");
        if gpu::hot_reload::EMBEDDED_SHADERS {
            ui.label("埋め込みシェーダー使用中(ホットリロード無効)");
        } else {
            ui.label(format!("{} を監視中", shader_dir().display()));
        }
        match &self.shader_error {
            None => {
                ui.colored_label(egui::Color32::from_rgb(64, 160, 64), "コンパイル OK");
            }
            Some(_) => {
                ui.colored_label(egui::Color32::from_rgb(220, 80, 80), "コンパイルエラー");
            }
        }
    }
}
