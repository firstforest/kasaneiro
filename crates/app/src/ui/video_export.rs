use crate::PaintApp;
use eframe::egui;
use video::{Stage, VideoJob};

const BAR_WIDTH: f32 = 220.0;

pub(crate) struct VideoExport {
    job: VideoJob,
    started_at: Option<f64>,
}

impl PaintApp {
    pub fn watch_video_export(&mut self, job: VideoJob) {
        self.replay_ui.video = Some(VideoExport {
            job,
            started_at: None,
        });
    }

    /// パネルを隠していても拾えるよう、毎フレーム ui() から呼ぶ
    pub(crate) fn poll_video_export(&mut self) {
        let Some(export) = &mut self.replay_ui.video else {
            return;
        };
        if let Some(result) = export.job.poll() {
            self.status_msg = Some(match result {
                Ok(path) => format!("動画を保存: {}", path.display()),
                Err(e) => e,
            });
            self.replay_ui.video = None;
        }
    }

    pub(crate) fn video_progress(&mut self, ui: &mut egui::Ui) {
        let Some(export) = &mut self.replay_ui.video else {
            return;
        };
        let now = ui.input(|i| i.time);
        let elapsed = now - *export.started_at.get_or_insert(now);
        let stage = export.job.stage();
        ui.add(
            egui::ProgressBar::new(stage.ratio() as f32)
                .desired_width(BAR_WIDTH)
                .text(stage.label(elapsed)),
        );
        // 帯を挟んで、描きながら押すタイマーから離す
        let cancel = ui
            .scope(|ui| {
                // メニューの見た目のままだと、押せる所がただの文字に見える
                ui.reset_style();
                let drawing = matches!(stage, Stage::Drawing { .. });
                ui.add_enabled(drawing, egui::Button::new("取り消し"))
            })
            .inner;
        super::name_button(&cancel, "動画の書き出しを取り消し");
        if cancel.clicked() {
            export.job.cancel();
        }
    }
}
