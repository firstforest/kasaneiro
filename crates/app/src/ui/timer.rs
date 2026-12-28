use crate::PaintApp;
use ::timer::{MINUTES, Phase, Urgency};
use eframe::egui;
use egui::containers::menu::{MenuButton, MenuConfig};

const PRESET_MINUTES: [u32; 5] = [5, 10, 15, 30, 60];
const TIME_FONT_SIZE: f32 = 18.0;
/// 数え始めたときにメニューの帯が高くなって、キャンバスが動かないようにする
pub(super) const MENU_BAR_HEIGHT: f32 = 28.0;

impl PaintApp {
    pub(crate) fn timer_menu(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        let (button, name) = self.timer_button(ui, now);
        let (response, _) = MenuButton::from_button(button)
            .config(MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
            .ui(ui, |ui| self.timer_controls(ui, now));
        super::name_button(&response, &name);
    }

    fn timer_button(&self, ui: &egui::Ui, now: f64) -> (egui::Button<'static>, String) {
        let phase = self.timer.phase();
        if phase == Phase::Ready {
            let button = egui::Button::new("⏱ タイマー").min_size(egui::vec2(0.0, MENU_BAR_HEIGHT));
            return (button, "タイマー".to_owned());
        }
        let time = self.timer.label(now);
        let icon = if phase == Phase::Paused { "⏸" } else { "⏱" };
        let text = egui::RichText::new(format!("{icon} {time}")).size(TIME_FONT_SIZE);
        let button = match self.timer.urgency(now) {
            Urgency::Calm => egui::Button::new(text.color(ui.visuals().strong_text_color())),
            Urgency::LastStretch => egui::Button::new(text.color(ui.visuals().warn_fg_color)),
            Urgency::Over => super::danger_button(text),
        };
        (
            button.min_size(egui::vec2(0.0, MENU_BAR_HEIGHT)),
            format!("タイマー {time}"),
        )
    }

    fn timer_controls(&mut self, ui: &mut egui::Ui, now: f64) {
        // メニューの見た目のままだと、押せる所と分の欄がただの文字に見える
        ui.reset_style();
        super::file_menu::menu_spacing(ui);
        match self.timer.phase() {
            Phase::Ready => {
                let mut minutes = self.timer.minutes();
                ui.horizontal(|ui| {
                    for preset in PRESET_MINUTES {
                        ui.selectable_value(&mut minutes, preset, format!("{preset}分"));
                    }
                });
                ui.horizontal(|ui| {
                    let field = ui.add(
                        egui::DragValue::new(&mut minutes)
                            .range(MINUTES)
                            .speed(0.1)
                            .suffix(" 分"),
                    );
                    field.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::DragValue, true, "タイマーの分")
                    });
                    self.timer.set_minutes(minutes);
                    if ui.add(start_button(ui)).clicked() {
                        self.timer.start(now);
                        ui.close();
                    }
                });
            }
            Phase::Running => {
                if ui.button("一時停止").clicked() {
                    self.timer.pause(now);
                    ui.close();
                }
                self.timer_reset_button(ui);
            }
            Phase::Paused => {
                if ui.button("再開").clicked() {
                    self.timer.start(now);
                    ui.close();
                }
                self.timer_reset_button(ui);
            }
        }
    }

    fn timer_reset_button(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        if ui.button("リセット").clicked() {
            self.timer.reset();
            ui.close();
        }
    }
}

fn start_button(ui: &egui::Ui) -> egui::Button<'static> {
    let selection = &ui.visuals().selection;
    egui::Button::new(egui::RichText::new("スタート").color(selection.stroke.color))
        .fill(selection.bg_fill)
}
