use crate::{FileModal, PaintApp};
use ::timelapse::{LENGTHS_SECS, Outline, Pace, SPEEDS};
use eframe::egui;
use video::TimelapseSettings;

pub(crate) struct TimelapseUi {
    pub settings: TimelapseSettings,
    /// 記録を全部読むので、画面を開いたときに一度だけ作る
    outline: Option<Outline>,
}

impl Default for TimelapseUi {
    fn default() -> Self {
        Self {
            settings: TimelapseSettings {
                pace: Pace::LengthSecs(60),
                shorten_waits: true,
            },
            outline: None,
        }
    }
}

impl PaintApp {
    pub(crate) fn open_timelapse_modal(&mut self) {
        self.timelapse.outline = self
            .studio
            .journal_bytes()
            .and_then(|bytes| journal::outline(&bytes).ok());
        self.file_modal = Some(FileModal::Timelapse);
    }

    pub(crate) fn timelapse_modal(&mut self, ctx: &egui::Context) {
        let mut start = false;
        let mut close = false;
        let response = egui::Modal::new(egui::Id::new("file_modal_timelapse")).show(ctx, |ui| {
            super::finger_spacing(ui);
            ui.heading("制作過程の動画");
            let TimelapseUi { settings, outline } = &mut self.timelapse;
            match outline {
                Some(outline) => ui.label(format!("記録の長さ: {}", minutes(outline.secs()))),
                None => ui.label("記録がありません"),
            };
            if self.journal_base.is_some() {
                ui.label(
                    egui::RichText::new("作品を開いた時点から始まります")
                        .weak()
                        .small(),
                );
            }
            egui::Grid::new("timelapse_pace").show(ui, |ui| {
                ui.label("動画の長さ");
                ui.horizontal(|ui| {
                    for secs in LENGTHS_SECS {
                        let label = match secs {
                            0..60 => format!("{secs}秒"),
                            _ => format!("{}分", secs / 60),
                        };
                        ui.selectable_value(&mut settings.pace, Pace::LengthSecs(secs), label);
                    }
                });
                ui.end_row();
                ui.label("または速さ");
                ui.horizontal(|ui| {
                    for times in SPEEDS {
                        ui.selectable_value(
                            &mut settings.pace,
                            Pace::Speed(times),
                            format!("{times}倍速"),
                        );
                    }
                });
                ui.end_row();
            });
            ui.checkbox(
                &mut settings.shorten_waits,
                "何も描いていない時間を短くする",
            );
            if let Some(outline) = outline {
                let plan = outline.plan(settings.pace, settings.shorten_waits);
                ui.label(format!("できあがり: 約{}", minutes(plan.video_secs())));
            }
            let on_screen_canvas = cfg!(target_arch = "wasm32") && outline.is_some();
            if on_screen_canvas && self.studio.filming_loses_wet_undo() {
                ui.label(
                    egui::RichText::new("水彩の「元に戻す」は使えなくなります")
                        .color(ui.visuals().warn_fg_color),
                );
            }
            let export = if on_screen_canvas && self.studio.document().is_unsaved() {
                "作品を保存して書き出す"
            } else {
                "書き出す…"
            };
            ui.horizontal(|ui| {
                start = ui
                    .add_enabled(outline.is_some(), egui::Button::new(export))
                    .clicked();
                close = ui.button("キャンセル").clicked();
            });
        });
        if start {
            self.file_modal = None;
            self.ask_save_timelapse();
        } else if close || response.should_close() {
            self.file_modal = None;
        }
    }
}

fn minutes(secs: u64) -> String {
    format!("{}分{:02}秒", secs / 60, secs % 60)
}
