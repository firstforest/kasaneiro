mod brush_cursor;
mod brush_gauge;
mod canvas;
mod file_menu;
mod layers;
mod mixpad;
mod palette;
mod panels;
mod quick_bar;
pub(crate) mod timelapse;
mod timer;
mod tools;
mod tuning;
mod video_export;

pub(crate) use tools::{SWATCH_WATER, SWATCH_WIPE};

use ::replay::{Player, Recorder, Recording};
use eframe::egui;

/// 背景と同じくらい暗い色・明るい色でも、どちらのテーマでも形が見える中間の灰色
pub(crate) const SWATCH_EDGE: egui::Stroke = egui::Stroke {
    width: 1.0,
    color: egui::Color32::from_gray(128),
};

pub(crate) fn swatch_button(rgb: [u8; 3], side: f32) -> egui::Button<'static> {
    egui::Button::new("")
        .fill(egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        .stroke(SWATCH_EDGE)
        .corner_radius(4.0)
        .min_size(egui::vec2(side, side))
}

pub(crate) fn name_button(response: &egui::Response, name: &str) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
}

pub(crate) fn tool_button(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let mut text = egui::RichText::new(label);
    if selected {
        text = text.color(ui.visuals().selection.stroke.color);
    }
    // 縁の太さはボタンの幅に入るので、選んだときに隣が動かないよう同じ太さの見えない縁を付けておく
    let mut button = egui::Button::new(text)
        .min_size(egui::vec2(0.0, 28.0))
        .stroke((3.0, egui::Color32::TRANSPARENT));
    if selected {
        button = button
            .fill(ui.visuals().selection.bg_fill)
            .stroke((3.0, ui.visuals().selection.stroke.color));
    }
    ui.add(button)
}

pub(crate) fn danger_button(label: impl Into<egui::RichText>) -> egui::Button<'static> {
    egui::Button::new(label.into().color(egui::Color32::WHITE))
        .fill(egui::Color32::from_rgb(200, 60, 60))
}

pub(crate) fn confirm_modal(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    text: &str,
    action: &str,
) -> Option<bool> {
    let mut decided = None;
    let response = egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        ui.heading(title);
        ui.label(text);
        ui.horizontal(|ui| {
            if ui.add(danger_button(action)).clicked() {
                decided = Some(true);
            }
            if ui.button("キャンセル").clicked() {
                decided = Some(false);
            }
        });
    });
    decided.or_else(|| response.should_close().then_some(false))
}

/// 指で押す Web 版のモーダルで、ボタンを大きくする
pub(crate) fn finger_spacing(ui: &mut egui::Ui) {
    if cfg!(target_arch = "wasm32") {
        ui.spacing_mut().button_padding = egui::vec2(12.0, 10.0);
        ui.spacing_mut().interact_size.y = 40.0;
        ui.spacing_mut().item_spacing.x = 12.0;
    }
}

pub(crate) fn ok_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(90, 190, 90)
    } else {
        egui::Color32::from_rgb(30, 120, 30)
    }
}

pub(crate) struct NamedStore {
    pub name: String,
    pub error: Option<String>,
    pub list: Vec<String>,
}

impl NamedStore {
    pub(crate) fn new(list: Vec<String>) -> Self {
        Self {
            name: String::new(),
            error: None,
            list,
        }
    }

    pub(crate) fn sanitize_input(&mut self) -> Result<String, String> {
        let clean = store::assets::sanitize_name(&self.name)?;
        self.name = clean.clone();
        Ok(clean)
    }

    pub(crate) fn name_row(
        &mut self,
        ui: &mut egui::Ui,
        hint: &str,
        relist: impl Fn() -> Vec<String>,
    ) -> Option<String> {
        let mut named = None;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text(hint)
                    .desired_width(180.0),
            );
            field.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, hint));
            if field.changed() {
                self.error = None;
            }
            if ui
                .add_enabled(!self.name.trim().is_empty(), egui::Button::new("保存"))
                .clicked()
            {
                match self.sanitize_input() {
                    Ok(name) => named = Some(name),
                    Err(e) => self.error = Some(e),
                }
            }
            if cfg!(not(target_arch = "wasm32")) {
                let reload = ui.button("↻").on_hover_text("一覧を再読込");
                name_button(&reload, "一覧を再読込");
                if reload.clicked() {
                    self.list = relist();
                }
            }
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        named
    }

    pub(crate) fn list_rows(&self, ui: &mut egui::Ui, button_label: &str) -> Option<String> {
        let mut picked = None;
        for name in &self.list {
            ui.horizontal(|ui| {
                let load = ui.button(button_label);
                name_button(&load, &format!("{button_label}: {name}"));
                if load.clicked() {
                    picked = Some(name.clone());
                }
                ui.label(name);
            });
        }
        picked
    }
}

pub(crate) struct PresetUi {
    pub store: NamedStore,
    pub pending: Option<String>,
    pub previous: Option<(params::SimParams, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Eyedropper {
    Brush,
    Slot,
}

#[derive(Clone)]
pub(crate) enum Overwrite {
    Pigment { slot: usize, name: String },
    Palette(String),
}

pub(crate) struct PaletteUi {
    pub store: NamedStore,
    pub eyedropper: Option<Eyedropper>,
    pub pigment_cache: Vec<(String, pigment::Pigment)>,
    pub palette_cache: Vec<(String, pigment::Palette)>,
    pub previous: Option<(pigment::Palette, String)>,
    /// 最初に変えたら `previous` へ移す
    pub before_edit: Option<(pigment::Palette, String)>,
    /// 同じ名前への保存は確認しない
    pub loaded: String,
    pub overwrite: Option<Overwrite>,
    /// 上書きを聞くために「色をつくる」を閉じている
    pub reopen_color_modal: bool,
    pub color_modal: bool,
}

pub(crate) struct ReplayUi {
    pub store: NamedStore,
    pub recorder: Option<Recorder>,
    pub pending_recording: Option<Recording>,
    pub player: Option<Player>,
    pub pending_name: Option<String>,
    pub pending_replay: Option<(Recording, pigment::Palette)>,
    /// Player::advance が params.brush_channel を記録値で上書きするため、再生終了時に戻す
    pub saved_channel: Option<u32>,
    pub video: Option<video_export::VideoExport>,
}
