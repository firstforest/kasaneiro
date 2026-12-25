//! UI 状態の構造体と、各パネル描画の `impl PaintApp`(パネルごとにファイルを分ける)。

mod canvas;
mod file_menu;
mod layers;
mod mixpad;
mod palette;
mod panels;
mod tools;
mod tuning;

pub(crate) use tools::{SWATCH_WATER, SWATCH_WIPE};

use ::replay::{Player, Recorder, Recording};
use eframe::egui;

/// 絵の具の色を塗った部品の縁。背景と同じくらい暗い色・明るい色でも、どちらのテーマでも形が見える中間の灰色
pub(crate) const SWATCH_EDGE: egui::Stroke = egui::Stroke {
    width: 1.0,
    color: egui::Color32::from_gray(128),
};

/// 色見本のボタン。文字がないので、呼び出し側が `name_button` で名前を付ける
pub(crate) fn swatch_button(rgb: [u8; 3], side: f32) -> egui::Button<'static> {
    egui::Button::new("")
        .fill(egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
        .stroke(SWATCH_EDGE)
        .corner_radius(4.0)
        .min_size(egui::vec2(side, side))
}

/// 文字がない・同じ文字が並ぶボタンに、対象を含む AccessKit の名前を付ける
pub(crate) fn name_button(response: &egui::Response, name: &str) {
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
}

/// 並んだ中から1つを選ぶツールのボタン。選択中は塗りと太枠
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

/// 元に戻せない操作を実行するボタン
pub(crate) fn danger_button(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.into()).color(egui::Color32::WHITE))
        .fill(egui::Color32::from_rgb(200, 60, 60))
}

/// 確認のモーダル。実行 = Some(true)、[キャンセル]・背景クリック・Esc = Some(false)、選んでいる間 None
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

/// 進行中・正常を表す文字の色
pub(crate) fn ok_color(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode {
        egui::Color32::from_rgb(90, 190, 90)
    } else {
        egui::Color32::from_rgb(30, 120, 30)
    }
}

/// 名前入力+保存+一覧の共通状態
pub(crate) struct NamedStore {
    pub name: String,
    /// 保存・読込に失敗した理由。名前の欄の下に出し、名前を直すと消える
    pub error: Option<String>,
    /// 保存時と ↻ で更新するキャッシュ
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

    /// 欄にも書き戻す。空になるなら Err で、欄は変えない
    pub(crate) fn sanitize_input(&mut self) -> Result<String, String> {
        let clean = store::assets::sanitize_name(&self.name)?;
        self.name = clean.clone();
        Ok(clean)
    }

    /// 名前欄・保存・一覧の再読込の行。保存が押されたら、正規化して欄へ反映した名前を返す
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
            // Web 版の一覧は埋め込みなので変わらない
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
    /// 上書き保存の確認の対象
    pub pending: Option<String>,
    /// 最後にプリセットを読み込む前の設定と名前
    pub previous: Option<(params::SimParams, String)>,
}

pub(crate) struct WorkUi {
    pub store: NamedStore,
    /// 確認モーダル(上書き保存 / 読込で現在の絵を破棄)の対象
    pub pending: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Eyedropper {
    /// その点の湿レイヤーの顔料構成を筆へ取る
    Brush,
    /// 選択中スロットの基本色へ、その点の表示色を入れる
    Slot,
}

/// 上書きの確認の対象
#[derive(Clone)]
pub(crate) enum Overwrite {
    Pigment { slot: usize, name: String },
    Palette(String),
}

pub(crate) struct PaletteUi {
    pub store: NamedStore,
    /// 次のキャンバスクリックで拾って解除する
    pub eyedropper: Option<Eyedropper>,
    /// 起動時に読み、保存後・↻ で更新する
    pub pigment_cache: Vec<(String, pigment::Pigment)>,
    pub palette_cache: Vec<(String, pigment::Palette)>,
    /// 最後にパレットの色を入れ替える前の4色と保存名
    pub previous: Option<(pigment::Palette, String)>,
    /// 「色をつくる」を開いたときの4色と保存名。最初に変えたら `previous` へ移す
    pub before_edit: Option<(pigment::Palette, String)>,
    /// 最後に読み込んだか保存したパレットの名前(同じ名前への保存は確認しない)
    pub loaded: String,
    pub overwrite: Option<Overwrite>,
    /// 上書きを聞くために「色をつくる」を閉じている
    pub reopen_color_modal: bool,
    /// 編集対象は選択中スロット = brush_channel
    pub color_modal: bool,
}

pub(crate) struct ReplayUi {
    pub store: NamedStore,
    pub recorder: Option<Recorder>,
    pub pending_recording: Option<Recording>,
    pub player: Option<Player>,
    /// 上書き保存の確認の対象
    pub pending_name: Option<String>,
    /// 絵を消して再生する確認の対象
    pub pending_replay: Option<(Recording, pigment::Palette)>,
    /// Player::advance が params.brush_channel を記録値で上書きするため、再生終了時に戻す
    pub saved_channel: Option<u32>,
    /// 同時に1本だけ
    pub video: Option<video::VideoJob>,
}
