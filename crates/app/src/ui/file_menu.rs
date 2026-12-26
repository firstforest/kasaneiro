//! 上部のメニューバー(ファイル・ヘルプ)と、そこから開くモーダル群。
//! 破壊操作(新規キャンバス・全部消す・同名作品への上書き保存・描いた絵を破棄する作品読込)はモーダル内の明示ボタンで確認する。

use crate::ui::{confirm_modal, danger_button};
use crate::{FileModal, PaintApp};
use canvas::CANVAS_PRESETS;
use canvas::CanvasSpec;
use eframe::egui;
use store::backup;

impl PaintApp {
    /// 項目クリックで menu_button は自動で閉じる(既定 PopupCloseBehavior=CloseOnClick)ので明示 close は不要
    pub(crate) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("ファイル", |ui| {
                menu_spacing(ui);
                // コンボの初期表示を現在の仕様に合わせてからモーダルへ
                if ui.button("新規キャンバス…").clicked() {
                    self.pending_canvas = self.studio.canvas_spec();
                    self.file_modal = Some(FileModal::NewCanvas);
                }
                if ui.button("作品…").clicked() {
                    self.open_work_modal();
                }
                // 上書き保存: 開いている作品へ確認なしで保存。まだ名前がなければ作品モーダルが開く
                if ui
                    .add(
                        egui::Button::new("上書き保存")
                            .shortcut_text(keymap::binding(keymap::Action::Save).chords[0].label()),
                    )
                    .clicked()
                {
                    self.save_current();
                }
                // 自動バックアップ(1世代)から戻す。残っているときだけ押せる
                let found = backup::latest();
                if ui
                    .add_enabled(found.is_some(), egui::Button::new("バックアップから復元…"))
                    .on_disabled_hover_text("バックアップなし")
                    .clicked()
                {
                    self.backup_found = found;
                    self.file_modal = Some(FileModal::BackupRestore);
                }
                if ui.button("設定プリセット…").clicked() {
                    self.preset_ui.store.list = store::presets::list();
                    self.preset_ui.store.error = None;
                    self.file_modal = Some(FileModal::Preset);
                }
                ui.separator();
                // 非破壊なので確認なしで即実行
                if ui.button("画像を書き出す (PNG)").clicked() {
                    self.save_snapshot();
                }
                // 制作過程の動画: 描いている間ずっと取っている記録を、早回しの動画にする
                if ui
                    .add_enabled(
                        self.replay_ui.video.is_none(),
                        egui::Button::new("制作過程の動画を書き出す (MP4)…"),
                    )
                    .clicked()
                {
                    self.file_modal = Some(FileModal::Timelapse);
                }
                ui.separator();
                if ui.button("全部消す…").clicked() {
                    self.file_modal = Some(FileModal::Clear);
                }
            });
            ui.menu_button("表示", |ui| {
                menu_spacing(ui);
                let label = if self.panels_hidden {
                    "左右のパネルを出す"
                } else {
                    "左右のパネルを隠す"
                };
                if ui
                    .add(egui::Button::new(label).shortcut_text(
                        keymap::binding(keymap::Action::TogglePanels).chords[0].label(),
                    ))
                    .clicked()
                {
                    self.set_panels_hidden(!self.panels_hidden);
                }
            });
            ui.menu_button("ヘルプ", |ui| {
                menu_spacing(ui);
                if ui
                    .add(egui::Button::new("操作説明…").shortcut_text(
                        keymap::binding(keymap::Action::ToggleHelp).chords[0].label(),
                    ))
                    .clicked()
                {
                    self.file_modal = Some(FileModal::Shortcuts);
                }
                if ui.button("かさねいろについて…").clicked() {
                    self.file_modal = Some(FileModal::About);
                }
            });
        });
    }

    /// 背景クリック/Esc/[キャンセル] はいずれも「実行せず閉じる」=安全側
    pub(crate) fn file_modals(&mut self, ctx: &egui::Context) {
        match self.file_modal {
            Some(FileModal::Work) => self.work_modal(ctx),
            Some(FileModal::WorkOverwrite) => self.work_overwrite_modal(ctx),
            Some(FileModal::WorkLoad) => self.work_load_modal(ctx),
            Some(FileModal::Preset) => self.preset_modal(ctx),
            Some(FileModal::PaletteOverwrite) => self.palette_overwrite_modal(ctx),
            Some(FileModal::Replay) => self.replay_modal(ctx),
            Some(FileModal::StrokeOverwrite) => self.stroke_overwrite_modal(ctx),
            Some(FileModal::PresetOverwrite) => self.preset_overwrite_modal(ctx),
            Some(FileModal::NewCanvas) => self.new_canvas_modal(ctx),
            Some(FileModal::Clear) => self.clear_modal(ctx),
            Some(FileModal::Shortcuts) => self.shortcuts_modal(ctx),
            Some(FileModal::About) => self.about_modal(ctx),
            Some(FileModal::BackupRestore) => self.backup_restore_modal(ctx),
            Some(FileModal::Timelapse) => self.timelapse_modal(ctx),
            None => {}
        }
    }

    pub(crate) fn open_work_modal(&mut self) {
        self.work_ui.store.list = store::works::list();
        self.work_ui.store.error = None;
        self.file_modal = Some(FileModal::Work);
    }

    /// 保存できたら閉じる。できなければ開いたまま、名前の欄の下に理由を出す
    fn work_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_work")).show(ctx, |ui| {
            ui.heading("作品");

            let named = self
                .work_ui
                .store
                .name_row(ui, "作品名", store::works::list);
            if let Some(name) = named {
                if store::works::exists(&name) {
                    self.work_ui.pending = Some(name);
                    self.file_modal = Some(FileModal::WorkOverwrite);
                } else if self.save_work_with_status(&name) {
                    self.file_modal = None;
                }
            }

            ui.separator();

            if let Some(name) = self.pick_work(ui) {
                if self.studio.has_picture() {
                    self.work_ui.pending = Some(name);
                    self.file_modal = Some(FileModal::WorkLoad);
                } else {
                    self.load_work(&name);
                    self.file_modal = None;
                }
            }

            ui.separator();
            if ui.button("閉じる").clicked() {
                self.file_modal = None;
            }
        });
        if response.should_close() {
            self.file_modal = None;
        }
    }

    /// 開く作品を選んだら、その名前を返す
    #[cfg(not(target_arch = "wasm32"))]
    fn pick_work(&mut self, ui: &mut egui::Ui) -> Option<String> {
        ui.label("保存済みの作品");
        let mut picked = None;
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                if self.work_ui.store.list.is_empty() {
                    ui.label(egui::RichText::new("まだありません").weak());
                } else {
                    picked = self.work_ui.store.list_rows(ui, "開く");
                }
            });
        picked
    }

    /// 選んだファイルは後のフレームで `poll_web_files` に届くので、ここでは常に None
    #[cfg(target_arch = "wasm32")]
    fn pick_work(&mut self, ui: &mut egui::Ui) -> Option<String> {
        if ui.button("ファイルを開く…").clicked() {
            self.work_ui.store.error = self.web_files.pick_work().err();
        }
        None
    }

    /// 保存できたら true
    pub(crate) fn save_work_with_status(&mut self, name: &str) -> bool {
        let result = self.save_work(name);
        let saved = result.is_ok();
        self.status_msg = Some(match result {
            Ok(status) => {
                self.work_ui.store.list = store::works::list();
                self.work_ui.store.error = None;
                status
            }
            Err(e) => {
                self.work_ui.store.error = Some(e.clone());
                e
            }
        });
        saved
    }

    /// [キャンセル]・背景クリック・Esc は保存せず作品モーダルへ戻る
    fn work_overwrite_modal(&mut self, ctx: &egui::Context) {
        let name = self.work_ui.pending.clone().unwrap_or_default();
        let text = format!("作品「{name}」は既にあります。いまのキャンバスで上書きしますか?");
        if let Some(ok) = confirm_modal(ctx, "work_overwrite", "上書き保存", &text, "上書きする")
        {
            self.work_ui.pending = None;
            let saved = ok && self.save_work_with_status(&name);
            self.file_modal = (!saved).then_some(FileModal::Work);
        }
    }

    /// [キャンセル]・背景クリック・Esc は読み込まず作品モーダルへ戻る
    fn work_load_modal(&mut self, ctx: &egui::Context) {
        let name = self.work_ui.pending.clone().unwrap_or_default();
        let text = format!("「{name}」を開くと、いまの絵は消えます(元に戻せません)");
        let decided = confirm_modal(ctx, "work_load", "作品を開く", &text, "破棄して開く");
        match decided {
            Some(true) => {
                self.work_ui.pending = None;
                self.load_work(&name);
                self.file_modal = None;
            }
            Some(false) => {
                self.work_ui.pending = None;
                #[cfg(target_arch = "wasm32")]
                self.web_files.forget_opened();
                self.file_modal = Some(FileModal::Work);
            }
            None => {}
        }
    }

    /// 自動バックアップから復元する確認。いまのキャンバスは破棄される。[キャンセル]・背景クリック・
    /// Esc は復元せず閉じる
    fn backup_restore_modal(&mut self, ctx: &egui::Context) {
        let Some(info) = self.backup_found.clone() else {
            self.file_modal = None;
            return;
        };
        let mut decided = None;
        let response =
            egui::Modal::new(egui::Id::new("file_modal_backup_restore")).show(ctx, |ui| {
                ui.heading("バックアップから復元");
                ui.label(format!("「{}」({})", info.name, info.time_label()));
                if self.studio.has_picture() {
                    ui.label("いまの絵は消えます(元に戻せません)");
                }
                ui.horizontal(|ui| {
                    let restore = if self.studio.has_picture() {
                        ui.add(danger_button("破棄して復元する"))
                    } else {
                        ui.button("復元する")
                    };
                    if restore.clicked() {
                        decided = Some(true);
                    }
                    if ui.button("キャンセル").clicked() {
                        decided = Some(false);
                    }
                });
            });
        if response.should_close() && decided.is_none() {
            decided = Some(false);
        }
        if let Some(ok) = decided {
            self.backup_found = None;
            self.file_modal = None;
            if ok {
                self.restore_backup(&info);
            }
        }
    }

    /// 制作過程の動画の書き出し: 記録の長さを見せ、動画の長さを選んで始める
    fn timelapse_modal(&mut self, ctx: &egui::Context) {
        let steps = self.studio.journal_steps();
        let mut start = false;
        let response = egui::Modal::new(egui::Id::new("file_modal_timelapse")).show(ctx, |ui| {
            ui.heading("制作過程の動画");
            match steps {
                Some(steps) => {
                    let secs = steps / 60;
                    ui.label(format!("記録の長さ: {}分{:02}秒", secs / 60, secs % 60));
                }
                None => {
                    ui.label("記録がありません");
                }
            }
            if self.journal_base.is_some() {
                ui.label(
                    egui::RichText::new("作品を開いた時点から始まります")
                        .weak()
                        .small(),
                );
            }
            ui.horizontal(|ui| {
                ui.label("動画の長さ");
                for (secs, label) in [(30, "30秒"), (60, "1分"), (120, "2分"), (300, "5分")] {
                    ui.selectable_value(&mut self.timelapse_secs, secs, label);
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(steps.is_some(), egui::Button::new("書き出す"))
                    .clicked()
                {
                    start = true;
                }
                if ui.button("キャンセル").clicked() {
                    self.file_modal = None;
                }
            });
        });
        if start {
            self.start_timelapse_export();
            self.file_modal = None;
        } else if response.should_close() {
            self.file_modal = None;
        }
    }

    fn preset_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_preset")).show(ctx, |ui| {
            ui.heading("設定プリセット");

            let named = self
                .preset_ui
                .store
                .name_row(ui, "プリセット名", store::presets::list);
            if let Some(name) = named {
                if store::presets::list().contains(&name) {
                    self.preset_ui.pending = Some(name);
                    self.file_modal = Some(FileModal::PresetOverwrite);
                } else if self.save_preset(&name) {
                    self.file_modal = None;
                }
            }

            ui.separator();

            ui.label("保存済みプリセット");
            let mut do_load = None;
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    if self.preset_ui.store.list.is_empty() {
                        ui.label(egui::RichText::new("まだありません").weak());
                    } else {
                        do_load = self.preset_ui.store.list_rows(ui, "読込");
                    }
                });
            if let Some(name) = do_load {
                match store::presets::load(&name) {
                    Ok(params) => {
                        self.replace_preset(params, name.clone());
                        self.status_msg = Some(format!("プリセット読込: {name}"));
                        self.file_modal = None;
                    }
                    Err(e) => self.preset_ui.store.error = Some(e),
                }
            }
            if ui
                .add_enabled(
                    self.preset_ui.previous.is_some(),
                    egui::Button::new("前の設定に戻す"),
                )
                .clicked()
                && let Some((params, name)) = self.preset_ui.previous.take()
            {
                self.replace_preset(params, name);
                self.status_msg = Some("前の設定に戻しました".to_owned());
                self.file_modal = None;
            }

            ui.separator();
            if ui.button("閉じる").clicked() {
                self.file_modal = None;
            }
        });
        if response.should_close() {
            self.file_modal = None;
        }
    }

    /// 前の値は「前の設定に戻す」のために残す
    fn replace_preset(&mut self, params: params::SimParams, name: String) {
        let old_params = std::mem::replace(self.studio.params_mut(), params);
        let old_name = std::mem::replace(&mut self.preset_ui.store.name, name);
        self.preset_ui.previous = Some((old_params, old_name));
    }

    /// 保存できたら true。できなければ名前の欄の下に理由を出す
    fn save_preset(&mut self, name: &str) -> bool {
        match store::presets::save(name, self.studio.params()) {
            Ok(path) => {
                self.preset_ui.store.list = store::presets::list();
                self.preset_ui.store.error = None;
                self.status_msg = Some(format!("保存: {}", path.display()));
                true
            }
            Err(e) => {
                self.preset_ui.store.error = Some(e);
                false
            }
        }
    }

    /// [キャンセル]・背景クリック・Esc は保存せずプリセットのモーダルへ戻る
    fn preset_overwrite_modal(&mut self, ctx: &egui::Context) {
        let name = self.preset_ui.pending.clone().unwrap_or_default();
        let text = format!("プリセット「{name}」は既にあります。いまの設定で上書きしますか?");
        if let Some(ok) = confirm_modal(ctx, "preset_overwrite", "上書き保存", &text, "上書きする")
        {
            self.preset_ui.pending = None;
            let saved = ok && self.save_preset(&name);
            self.file_modal = (!saved).then_some(FileModal::Preset);
        }
    }

    fn new_canvas_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_new_canvas")).show(ctx, |ui| {
            // 選び直すたびに大きさが変わると、中央に置き直されてボタンの位置がずれる
            ui.set_width(300.0);
            ui.heading("新規キャンバス");
            let loses = self.studio.has_picture();
            if loses {
                ui.label("いまの絵は消えます(元に戻せません)");
            }
            ui.label(
                egui::RichText::new(format!("現在 {}", canvas_title(self.studio.canvas_spec())))
                    .weak()
                    .small(),
            );
            egui::ComboBox::from_id_salt("new_canvas_size")
                .selected_text(canvas_title(self.pending_canvas))
                .show_ui(ui, |ui| {
                    for preset in CANVAS_PRESETS {
                        ui.selectable_value(
                            &mut self.pending_canvas,
                            preset.spec,
                            canvas_title(preset.spec),
                        );
                    }
                });
            ui.horizontal(|ui| {
                let create = if loses {
                    ui.add(danger_button("破棄して作成する"))
                } else {
                    ui.button("作成する")
                };
                if create.clicked() {
                    let spec = self.pending_canvas;
                    self.recreate_canvas(spec);
                    self.status_msg = Some(format!("新規キャンバス: {}", canvas_title(spec)));
                    self.file_modal = None;
                }
                if ui.button("キャンセル").clicked() {
                    self.file_modal = None;
                }
            });
        });
        if response.should_close() {
            self.file_modal = None;
        }
    }

    fn shortcuts_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_shortcuts")).show(ctx, |ui| {
            ui.set_width(820.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading("操作説明");
            ui.separator();
            // 節ごとに Grid を分けると列の位置が節ごとにずれるので、1つの Grid に見出し行を挟む
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.7)
                .show(ui, |ui| {
                    egui::Grid::new("shortcuts")
                        .num_columns(2)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            for (i, section) in keymap::SECTIONS.iter().enumerate() {
                                if i > 0 {
                                    ui.end_row();
                                }
                                ui.label(egui::RichText::new(section.title).strong());
                                ui.label(egui::RichText::new(section.note).weak().small());
                                ui.end_row();
                                for binding in section.bindings {
                                    ui.horizontal(|ui| {
                                        for (k, chord) in binding.chords.iter().enumerate() {
                                            if k > 0 {
                                                ui.label(egui::RichText::new("/").weak());
                                            }
                                            ui.label(egui::RichText::new(chord.label()).code());
                                        }
                                    });
                                    ui.label(binding.description);
                                    ui.end_row();
                                }
                            }
                        });
                });
            ui.separator();
            if ui.button("閉じる").clicked() {
                self.file_modal = None;
            }
        });
        if response.should_close() {
            self.file_modal = None;
        }
    }

    /// mixbox のクレジットは CC BY-NC 4.0 の表示義務。M PLUS 1p はフォントを埋め込むので OFL 全文をここに出す。
    /// クレート一覧は assets/licenses/third-party.txt を埋め込む。依存を追加・更新したら、同ファイル冒頭の
    /// コマンドで再生成する
    fn about_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_about")).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.heading(format!("かさねいろ v{}", env!("CARGO_PKG_VERSION")));
            ui.label(
                egui::RichText::new("水彩シミュレーションペイントツール")
                    .weak()
                    .small(),
            );
            ui.separator();

            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("混色エンジン").strong());
                    ui.label("Mixbox © Secret Weapons — CC BY-NC 4.0(非商用)ライセンスで使用");
                    ui.horizontal(|ui| {
                        ui.hyperlink_to("Mixbox", "https://scrtwpns.com/mixbox/");
                        ui.hyperlink_to(
                            "CC BY-NC 4.0",
                            "https://creativecommons.org/licenses/by-nc/4.0/",
                        );
                    });
                    ui.label(
                        egui::RichText::new("このため、かさねいろ自体も非商用利用に限られます")
                            .weak()
                            .small(),
                    );
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("UI フォント").strong());
                    ui.label("M PLUS 1p © The M+ FONTS Project — SIL Open Font License 1.1");
                    egui::CollapsingHeader::new("OFL 1.1 全文")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(include_str!(
                                    "../../../../assets/fonts/OFL.txt"
                                ))
                                .weak()
                                .small(),
                            );
                        });
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("依存ライブラリ").strong());
                    egui::CollapsingHeader::new("Rust クレート一覧(名前 — ライセンス)")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(include_str!(
                                    "../../../../assets/licenses/third-party.txt"
                                ))
                                .weak()
                                .small(),
                            );
                        });
                });

            ui.separator();
            if ui.button("閉じる").clicked() {
                self.file_modal = None;
            }
        });
        if response.should_close() {
            self.file_modal = None;
        }
    }

    fn clear_modal(&mut self, ctx: &egui::Context) {
        let decided = confirm_modal(
            ctx,
            "clear",
            "全部消す",
            "いまの絵は、下書き・清書・乾いた層もすべて消えます(元に戻せません)",
            "全部消す",
        );
        if let Some(ok) = decided {
            self.file_modal = None;
            if ok {
                self.clear_canvas();
                self.status_msg = Some("全部消しました".to_owned());
            }
        }
    }

    fn replay_modal(&mut self, ctx: &egui::Context) {
        let decided = confirm_modal(
            ctx,
            "replay",
            "再生",
            "再生は白紙から始めます。いまの絵は消えます(元に戻せません)",
            "破棄して再生する",
        );
        if let Some(ok) = decided {
            self.file_modal = None;
            if let Some((recording, palette)) = self.replay_ui.pending_replay.take()
                && ok
            {
                self.start_replay(recording, palette);
            }
        }
    }
}

/// ペンで押せるよう、メニューの項目の高さを確保する
fn menu_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().button_padding.y = 4.0;
}

/// 選択肢にあれば「名前(寸法)」、なければ寸法だけ(作品から読んだ仕様など)
fn canvas_title(spec: CanvasSpec) -> String {
    match CANVAS_PRESETS.iter().find(|p| p.spec == spec) {
        Some(preset) => format!("{}({})", preset.name, spec.label()),
        None => spec.label(),
    }
}
