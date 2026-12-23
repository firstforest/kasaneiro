//! UI 状態の構造体と、各パネル描画の `impl PaintApp`(パネルごとにファイルを分ける)。

mod canvas;
mod file_menu;
mod layers;
mod mixpad;
mod palette;
mod panels;
mod tools;
mod tuning;

use ::replay::{Player, Recorder, Recording};
use eframe::egui;
use std::path::PathBuf;

/// 名前入力+保存+一覧の共通状態
pub(crate) struct NamedStore {
    pub name: String,
    /// 保存時と ↻ で更新するキャッシュ
    pub list: Vec<String>,
}

impl NamedStore {
    pub(crate) fn new(list: Vec<String>) -> Self {
        Self {
            name: String::new(),
            list,
        }
    }

    /// 欄にも書き戻す。空になるなら Err で、欄は変えない
    pub(crate) fn sanitize_input(&mut self) -> Result<String, String> {
        let clean = store::assets::sanitize_name(&self.name)?;
        self.name = clean.clone();
        Ok(clean)
    }

    /// 保存が押されたら名前を正規化して欄へ反映してから `save(name)` を実行し、表示用ステータス
    /// 文字列を返す(押されなければ None)
    pub(crate) fn save_controls(
        &mut self,
        ui: &mut egui::Ui,
        hint: &str,
        save: impl FnOnce(&str) -> Result<PathBuf, String>,
        relist: impl Fn() -> Vec<String>,
    ) -> Option<String> {
        let mut status = None;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text(hint)
                    .desired_width(140.0),
            );
            let name = self.name.trim().to_owned();
            if ui
                .add_enabled(!name.is_empty(), egui::Button::new("保存"))
                .clicked()
            {
                status = Some(match self.sanitize_input() {
                    Ok(clean) => match save(&clean) {
                        Ok(path) => {
                            self.list = relist();
                            format!("保存: {}", path.display())
                        }
                        Err(e) => e,
                    },
                    Err(e) => e,
                });
            }
            if ui.button("↻").on_hover_text("一覧を再読込").clicked() {
                self.list = relist();
            }
        });
        status
    }

    pub(crate) fn list_rows(&self, ui: &mut egui::Ui, button_label: &str) -> Option<String> {
        let mut picked = None;
        for name in &self.list {
            ui.horizontal(|ui| {
                if ui.button(button_label).clicked() {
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

pub(crate) struct PaletteUi {
    pub store: NamedStore,
    /// 次のキャンバスクリックで拾って解除する
    pub eyedropper: Option<Eyedropper>,
    /// 起動時に読み、保存後・↻ で更新する
    pub pigment_cache: Vec<(String, pigment::Pigment)>,
    pub palette_cache: Vec<(String, pigment::Palette)>,
    /// 編集対象は選択中スロット = brush_channel
    pub color_modal: bool,
}

pub(crate) struct ReplayUi {
    pub store: NamedStore,
    pub recorder: Option<Recorder>,
    pub pending_recording: Option<Recording>,
    pub player: Option<Player>,
    /// Player::advance が params.brush_channel を記録値で上書きするため、再生終了時に戻す
    pub saved_channel: Option<u32>,
    /// 同時に1本だけ
    pub video: Option<video::VideoJob>,
}
