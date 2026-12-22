//! 上部のメニューバー(ファイル・ヘルプ)と、そこから開くモーダル群。
//! 破壊操作(新規キャンバス・全部消す・同名作品への上書き保存・描いた絵を破棄する作品読込)はモーダル内の明示ボタンで確認する。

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
                // コンボの初期表示を現在の仕様に合わせてからモーダルへ
                if ui.button("新規キャンバス…").clicked() {
                    self.pending_canvas = self.canvas;
                    self.file_modal = Some(FileModal::NewCanvas);
                }
                if ui.button("作品…").clicked() {
                    self.work_ui.store.list = store::works::list();
                    self.file_modal = Some(FileModal::Work);
                }
                // 上書き保存: 開いている作品へ確認なしで保存。まだ名前がなければ作品モーダルが開く
                let save_hint = match &self.current_work {
                    Some(name) => format!("作品「{name}」へ上書き保存"),
                    None => "まだ名前がないので、作品の画面で名前を付けて保存".to_owned(),
                };
                if ui
                    .add(egui::Button::new("上書き保存").shortcut_text(
                        keymap::binding(keymap::Action::Save).chords[0].label(),
                    ))
                    .on_hover_text(save_hint)
                    .clicked()
                {
                    self.save_current();
                }
                // 自動バックアップ(1世代)から戻す。残っているときだけ押せる
                let found = backup::latest();
                if ui
                    .add_enabled(found.is_some(), egui::Button::new("バックアップから復元…"))
                    .on_hover_text(format!(
                        "描いている間 {} 分ごとと終了時に、保存していない絵を1つだけ自動で残しています",
                        backup::INTERVAL.as_secs() / 60
                    ))
                    .clicked()
                {
                    self.backup_found = found;
                    self.file_modal = Some(FileModal::BackupRestore);
                }
                if ui.button("設定プリセット…").clicked() {
                    self.preset_ui.store.list = store::presets::list();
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
                    .on_hover_text(
                        "描き始めてからの操作の記録を別のキャンバスで流し直して、早回しの動画にする(ffmpeg を使う)",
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
            ui.menu_button("ヘルプ", |ui| {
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
            Some(FileModal::NewCanvas) => self.new_canvas_modal(ctx),
            Some(FileModal::Clear) => self.clear_modal(ctx),
            Some(FileModal::Shortcuts) => self.shortcuts_modal(ctx),
            Some(FileModal::About) => self.about_modal(ctx),
            Some(FileModal::BackupRestore) => self.backup_restore_modal(ctx),
            Some(FileModal::Timelapse) => self.timelapse_modal(ctx),
            None => {}
        }
    }

    /// save_work/load_work は &mut self なので NamedStore::save_controls を使わず直書きする
    fn work_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_work")).show(ctx, |ui| {
            ui.heading("作品");

            let mut do_save = false;
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.work_ui.store.name)
                        .hint_text("作品名")
                        .desired_width(200.0),
                )
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "作品名")
                });
                let has_name = !self.work_ui.store.name.trim().is_empty();
                if ui
                    .add_enabled(has_name, egui::Button::new("保存"))
                    .on_hover_text("描きかけの全状態(湿レイヤー・乾燥レイヤー・線画・パレット)を1ファイルに保存")
                    .clicked()
                {
                    do_save = true;
                }
                if ui.button("↻").on_hover_text("一覧を再読込").clicked() {
                    self.work_ui.store.list = store::works::list();
                }
            });
            if do_save {
                match self.work_ui.store.sanitize_input() {
                    Ok(name) if store::works::exists(&name) => {
                        self.work_ui.pending = Some(name);
                        self.file_modal = Some(FileModal::WorkOverwrite);
                    }
                    Ok(name) => self.save_work_with_status(&name),
                    Err(e) => self.status_msg = Some(e),
                }
            }

            ui.separator();

            ui.label("保存済みの作品");
            let mut do_load = None;
            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                if self.work_ui.store.list.is_empty() {
                    ui.label(egui::RichText::new("保存された作品はありません").weak());
                } else {
                    do_load = self.work_ui.store.list_rows(ui, "読込");
                }
            });
            if let Some(name) = do_load {
                if self.canvas_has_content() {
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

    pub(crate) fn save_work_with_status(&mut self, name: &str) {
        self.status_msg = Some(match self.save_work(name) {
            Ok(path) => {
                self.work_ui.store.list = store::works::list();
                format!("保存: {}", path.display())
            }
            Err(e) => e,
        });
    }

    /// [キャンセル]・背景クリック・Esc は保存せず作品モーダルへ戻る
    fn work_overwrite_modal(&mut self, ctx: &egui::Context) {
        let name = self.work_ui.pending.clone().unwrap_or_default();
        let mut decided = None;
        let response =
            egui::Modal::new(egui::Id::new("file_modal_work_overwrite")).show(ctx, |ui| {
                ui.heading("上書き保存");
                ui.label(format!(
                    "作品「{name}」は既にあります。いまのキャンバスで上書きしますか?"
                ));
                ui.horizontal(|ui| {
                    if ui.add(danger_button("上書きする")).clicked() {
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
            self.work_ui.pending = None;
            if ok {
                self.save_work_with_status(&name);
            }
            self.file_modal = Some(FileModal::Work);
        }
    }

    /// [キャンセル]・背景クリック・Esc は読み込まず作品モーダルへ戻る
    fn work_load_modal(&mut self, ctx: &egui::Context) {
        let name = self.work_ui.pending.clone().unwrap_or_default();
        let mut decided = None;
        let response = egui::Modal::new(egui::Id::new("file_modal_work_load")).show(ctx, |ui| {
            ui.heading("作品を開く");
            ui.label(format!(
                "「{name}」を開くと、いまのキャンバスは破棄されます。元に戻すで復帰できません\
                 (残すなら先に作品保存を)"
            ));
            ui.horizontal(|ui| {
                if ui.add(danger_button("破棄して開く")).clicked() {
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
        match decided {
            Some(true) => {
                self.work_ui.pending = None;
                self.load_work(&name);
                self.file_modal = None;
            }
            Some(false) => {
                self.work_ui.pending = None;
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
                ui.label(format!(
                    "「{}」の自動バックアップ({})があります。",
                    info.name,
                    info.time_label()
                ));
                ui.label(
                    egui::RichText::new(
                        "復元すると、いまのキャンバスは破棄されます。復元した絵は、\
                         作品の画面で名前を確かめて保存してください",
                    )
                    .weak()
                    .small(),
                );
                ui.horizontal(|ui| {
                    let restore = if self.canvas_has_content() {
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
        let steps = self.journal_steps();
        let mut start = false;
        let response = egui::Modal::new(egui::Id::new("file_modal_timelapse")).show(ctx, |ui| {
            ui.heading("制作過程の動画");
            match steps {
                Some(steps) => {
                    let secs = steps / 60;
                    ui.label(format!(
                        "記録の長さ: {}分{:02}秒",
                        secs / 60,
                        secs % 60
                    ));
                }
                None => {
                    ui.label("この絵は制作過程を記録していません");
                }
            }
            if self.journal_base.is_some() {
                ui.label(
                    egui::RichText::new(
                        "記録を持たない作品を開いて描き足した絵なので、動画は開いた時点の絵から始まります",
                    )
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
            ui.label(
                egui::RichText::new(
                    "描いたときの計算をやり直すので、長く描いた絵ほど書き出しに時間がかかります。\
                     書き出しの間も描き続けられます(進み具合は左下に出ます)",
                )
                .weak()
                .small(),
            );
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
            ui.label(
                egui::RichText::new(
                    "味付けスライダーなどのパラメータ(SimParams)一式を名前を付けて保存/読込します",
                )
                .weak()
                .small(),
            );

            // store::presets::save は params 値だけ要るので save_controls の closure に載る
            let params = self.params;
            if let Some(status) = self.preset_ui.store.save_controls(
                ui,
                "プリセット名",
                |name| store::presets::save(name, &params),
                store::presets::list,
            ) {
                self.status_msg = Some(status);
            }

            ui.separator();

            ui.label("保存済みプリセット");
            let mut do_load = None;
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    if self.preset_ui.store.list.is_empty() {
                        ui.label(egui::RichText::new("保存されたプリセットはありません").weak());
                    } else {
                        do_load = self.preset_ui.store.list_rows(ui, "読込");
                    }
                });
            if let Some(name) = do_load {
                match store::presets::load(&name) {
                    Ok(params) => {
                        self.params = params;
                        self.preset_ui.store.name = name;
                        self.file_modal = None;
                    }
                    Err(e) => self.status_msg = Some(e),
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

    fn new_canvas_modal(&mut self, ctx: &egui::Context) {
        let response = egui::Modal::new(egui::Id::new("file_modal_new_canvas")).show(ctx, |ui| {
            ui.heading("新規キャンバス");
            ui.label(
                egui::RichText::new(
                    "現在のキャンバスを破棄して選択した紙で作り直します。\
                     保存していない絵は消えます(残すなら先に作品保存を)",
                )
                .weak()
                .small(),
            );
            if self.pending_canvas != self.canvas {
                ui.label(
                    egui::RichText::new(format!("現在 {}", canvas_title(self.canvas)))
                        .weak()
                        .small(),
                );
            }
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
                if ui.button("作成する").clicked() {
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
            ui.set_max_width(560.0);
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
        let response = egui::Modal::new(egui::Id::new("file_modal_clear")).show(ctx, |ui| {
            ui.heading("全部消す");
            ui.label(
                egui::RichText::new(
                    "キャンバスを空に戻します。元に戻すで復帰できません(残すなら先に作品保存を)",
                )
                .weak()
                .small(),
            );
            ui.horizontal(|ui| {
                if ui.add(danger_button("はい、全部消す")).clicked() {
                    self.clear_canvas();
                    self.status_msg = Some("全部消しました".to_owned());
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
}

fn danger_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label).color(egui::Color32::WHITE))
        .fill(egui::Color32::from_rgb(200, 60, 60))
}

/// 選択肢にあれば「名前(寸法)」、なければ寸法だけ(作品から読んだ仕様など)
fn canvas_title(spec: CanvasSpec) -> String {
    match CANVAS_PRESETS.iter().find(|p| p.spec == spec) {
        Some(preset) => format!("{}({})", preset.name, spec.label()),
        None => spec.label(),
    }
}
