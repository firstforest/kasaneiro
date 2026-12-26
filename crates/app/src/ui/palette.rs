//! パレット編集パネル。
//!
//! スウォッチのクリックは筆に色を取る操作なので、「色をつくる」(選択中スロットの編集)は
//! クリックと別の入口(ボタン・右クリックメニュー)から開くモーダルに分ける。

use crate::PaintApp;
use crate::ui::{
    Eyedropper, Overwrite, SWATCH_EDGE, confirm_modal, danger_button, name_button, swatch_button,
};
use eframe::egui;

/// クリック不可の小さな色角丸
fn palette_chips(ui: &mut egui::Ui, palette: &pigment::Palette) {
    for p in &palette.pigments {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
        ui.painter().rect(
            rect,
            3.0,
            egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]),
            SWATCH_EDGE,
            egui::StrokeKind::Inside,
        );
    }
}

/// 色相順(彩度の低いグレー系は最後に、明→暗)。探すのは「あの青っぽい色」のような色の記憶なので、
/// 名前順より色相順が目で辿れる。返り値は cache への添字列(cache 自体はファイル名順のまま)
fn hue_order(cache: &[(String, pigment::Pigment)]) -> Vec<usize> {
    let key = |p: &pigment::Pigment| -> (u8, f32) {
        let c = egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]);
        let hsva = egui::ecolor::Hsva::from(c);
        if hsva.s < 0.15 {
            (1, -hsva.v) // グレー系グループ: 明るい順
        } else {
            (0, hsva.h) // 有彩色グループ: 色相環順
        }
    };
    let mut order: Vec<usize> = (0..cache.len()).collect();
    order.sort_by(|&a, &b| {
        let (ga, ka) = key(&cache[a].1);
        let (gb, kb) = key(&cache[b].1);
        ga.cmp(&gb)
            .then(ka.total_cmp(&kb))
            .then_with(|| cache[a].0.cmp(&cache[b].0))
    });
    order
}

impl PaintApp {
    pub(crate) fn palette_panel(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        self.pigment_library_section(ui);
        ui.separator();
        self.palette_file_section(ui);
    }

    /// 4色を入れ替える前に呼ぶ。[`Self::previous_palette_button`] で戻せるようにする
    pub(crate) fn keep_previous_palette(&mut self) {
        self.palette_ui.previous = Some((
            self.studio.palette().clone(),
            self.palette_ui.store.name.clone(),
        ));
        self.palette_ui.before_edit = None;
    }

    /// 「色をつくる」で(キャンバスから拾うのも含む)最初に変えたとき、開く前の4色を「前の4色に戻す」に残す
    pub(crate) fn keep_palette_before_edit(&mut self) {
        if let Some(before) = self.palette_ui.before_edit.take() {
            self.palette_ui.previous = Some(before);
        }
    }

    /// いまの4色と入れ替えるので、もう一度押すと戻す前の4色になる
    pub(crate) fn previous_palette_button(&mut self, ui: &mut egui::Ui) {
        let clicked = ui
            .add_enabled(
                self.palette_ui.previous.is_some(),
                egui::Button::new("前の4色に戻す"),
            )
            .clicked();
        if clicked && let Some((palette, name)) = self.palette_ui.previous.take() {
            self.keep_previous_palette();
            self.studio.set_palette(palette);
            self.palette_ui.store.name = name;
            self.palette_ui.loaded.clear();
            self.status_msg = Some("前の4色に戻しました".to_owned());
        }
    }

    /// 編集対象は選択中スロット(最後に押した色スウォッチ)
    pub(crate) fn color_edit_button(&mut self, ui: &mut egui::Ui) {
        let ch = self.studio.params().brush_channel.min(3) as usize;
        if ui.button(format!("色をつくる(#{})…", ch + 1)).clicked() {
            self.open_color_modal();
        }
    }

    pub(crate) fn open_color_modal(&mut self) {
        self.palette_ui.color_modal = true;
        self.palette_ui.before_edit = Some((
            self.studio.palette().clone(),
            self.palette_ui.store.name.clone(),
        ));
    }

    pub(crate) fn eyedropper_control(&mut self, ui: &mut egui::Ui) {
        let armed = self.palette_ui.eyedropper.is_some();
        if ui
            .selectable_label(armed, "💧 スポイト")
            .on_hover_text(format!(
                "濡れた絵の具を筆に取る({})",
                keymap::binding(keymap::Action::HoldEyedropper).chords[0].label()
            ))
            .clicked()
        {
            self.palette_ui.eyedropper = if armed { None } else { Some(Eyedropper::Brush) };
        }
    }

    pub(crate) fn eyedropper_status(&self, ui: &mut egui::Ui) {
        let text = match self.palette_ui.eyedropper {
            Some(Eyedropper::Brush) => "💧 → 筆".to_owned(),
            Some(Eyedropper::Slot) => format!(
                "キャンバスから拾う → #{}",
                self.studio.params().brush_channel.min(3) + 1
            ),
            None => return,
        };
        ui.colored_label(ui.visuals().hyperlink_color, text);
    }

    /// 編集対象は brush_channel。編集は即時反映済みなので閉じても失われない
    pub(crate) fn color_edit_modal(&mut self, ctx: &egui::Context) {
        if !self.palette_ui.color_modal {
            return;
        }
        let response = egui::Modal::new(egui::Id::new("color_edit_modal")).show(ctx, |ui| {
            ui.set_max_width(320.0);
            ui.heading("色をつくる");
            self.color_edit_body(ui);
            ui.separator();
            if ui.button("閉じる").clicked() {
                self.palette_ui.color_modal = false;
            }
        });
        if response.should_close() {
            self.palette_ui.color_modal = false;
        }
    }

    fn color_edit_body(&mut self, ui: &mut egui::Ui) {
        let ch = self.studio.params().brush_channel.min(3) as usize;
        let mut changed = false;
        let mut p = self.studio.palette().pigments[ch].clone();
        let mut pick = false;
        ui.horizontal(|ui| {
            let color = ui.color_edit_button_srgb(&mut p.rgb);
            name_button(&color, "色");
            changed |= color.changed();
            ui.label(format!("#{}", ch + 1));
            let field = ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(140.0));
            field.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "色の名前")
            });
            changed |= field.changed();
            pick = ui.button("キャンバスから拾う").clicked();
        });
        if pick {
            // モーダルはキャンバスへのクリックを塞ぐので閉じて待機し、拾ったら開き直す
            self.palette_ui.eyedropper = Some(Eyedropper::Slot);
            self.palette_ui.color_modal = false;
        }
        // per-顔料の密度 ρ は「沈着の速さ」。表示の被覆率カーブ(SimParams の
        // pigment_density)とは別概念なので用語を分ける
        changed |= ui
            .add(egui::Slider::new(&mut p.density, 0.1..=2.0).text("沈みやすさ"))
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut p.staining, 0.0..=1.0).text("染みつき(落ちにくさ)"))
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut p.granulation, 0.0..=1.0).text("粒状感(紙目のザラつき)"))
            .changed();
        changed |= ui
            .add(egui::Slider::new(&mut p.mobility, 0.1..=2.0).text("粒の細かさ(伸び)"))
            .changed();

        if changed {
            self.keep_palette_before_edit();
            self.studio.set_pigment(ch, p);
        }

        let has_name = !self.studio.palette().pigments[ch].name.trim().is_empty();
        if ui
            .add_enabled(has_name, egui::Button::new("この色をとっておく"))
            .clicked()
        {
            self.save_pigment_or_ask(ch);
        }
    }

    /// 同じ名前で中身の違う色がライブラリにあれば、上書きを確認してから残す
    pub(crate) fn save_pigment_or_ask(&mut self, slot: usize) {
        let pigment = &self.studio.palette().pigments[slot];
        let name = store::assets::sanitize_name(&pigment.name).unwrap_or_default();
        let saved = pigment::Pigment {
            name: name.clone(),
            ..pigment.clone()
        };
        let conflicts = self.palette_ui.pigment_cache.iter().any(|(n, p)| {
            *n == name
                && pigment::Pigment {
                    name: name.clone(),
                    ..p.clone()
                } != saved
        });
        if conflicts {
            self.ask_overwrite(Overwrite::Pigment { slot, name });
        } else {
            self.save_pigment_to_library(slot);
        }
    }

    /// 「色をつくる」の上に重ねず、いったん閉じて聞く
    fn ask_overwrite(&mut self, target: Overwrite) {
        self.palette_ui.reopen_color_modal = std::mem::take(&mut self.palette_ui.color_modal);
        self.palette_ui.overwrite = Some(target);
        self.file_modal = Some(crate::FileModal::PaletteOverwrite);
    }

    /// 色・パレットの上書きの確認。[キャンセル]・背景クリック・Esc は保存しない
    pub(crate) fn palette_overwrite_modal(&mut self, ctx: &egui::Context) {
        let Some(target) = self.palette_ui.overwrite.clone() else {
            self.file_modal = None;
            return;
        };
        let text = match &target {
            Overwrite::Pigment { name, .. } => {
                format!("色「{name}」は既にあります。いまの色で上書きしますか?")
            }
            Overwrite::Palette(name) => {
                format!("パレット「{name}」は既にあります。いまの4色で上書きしますか?")
            }
        };
        let Some(ok) = confirm_modal(ctx, "palette_overwrite", "上書き保存", &text, "上書きする")
        else {
            return;
        };
        self.palette_ui.overwrite = None;
        self.file_modal = None;
        self.palette_ui.color_modal = std::mem::take(&mut self.palette_ui.reopen_color_modal);
        if ok {
            match target {
                Overwrite::Pigment { slot, .. } => self.save_pigment_to_library(slot),
                Overwrite::Palette(name) => self.save_palette(&name),
            }
        }
    }

    fn save_palette(&mut self, name: &str) {
        self.status_msg = Some(match store::palettes::save(name, self.studio.palette()) {
            Ok(path) => {
                self.palette_ui.palette_cache = store::palettes::load_all();
                self.palette_ui.loaded = name.to_owned();
                format!("保存: {}", path.display())
            }
            Err(e) => e,
        });
    }

    /// 保存名 = 顔料名。保存名はファイル名として正規化されるので、変わった場合はパレット上の
    /// 顔料名もその名前に揃える
    pub(crate) fn save_pigment_to_library(&mut self, slot: usize) {
        let pigment = self.studio.palette().pigments[slot].clone();
        self.status_msg = Some(match store::pigments::save(&pigment.name, &pigment) {
            Ok((path, saved_name)) => {
                if saved_name != pigment.name {
                    self.studio.rename_pigment(slot, saved_name);
                }
                self.palette_ui.pigment_cache = store::pigments::load_all();
                format!("保存: {}", path.display())
            }
            Err(e) => e,
        });
    }

    /// クリックで選択中スロット(brush_channel)へ読み込む
    fn pigment_library_section(&mut self, ui: &mut egui::Ui) {
        let ch = self.studio.params().brush_channel.min(3) as usize;
        ui.horizontal(|ui| {
            ui.strong(format!(
                "色ライブラリ({}色)→ #{}",
                self.palette_ui.pigment_cache.len(),
                ch + 1
            ));
            let reload = ui.button("↻").on_hover_text("一覧を再読込");
            name_button(&reload, "色ライブラリを再読込");
            if reload.clicked() {
                self.palette_ui.pigment_cache = store::pigments::load_all();
            }
        });
        if self.palette_ui.pigment_cache.is_empty() {
            ui.label(egui::RichText::new("まだありません").weak().small());
            return;
        }

        /// ループ内では溜めるだけ。self の可変借用はループの外で
        enum Act {
            Load(usize, String, pigment::Pigment),
            Delete(String),
        }
        let mut act: Option<Act> = None;
        let order = hue_order(&self.palette_ui.pigment_cache);
        ui.horizontal_wrapped(|ui| {
            for idx in order {
                let (name, p) = &self.palette_ui.pigment_cache[idx];
                let in_slot = self.studio.palette().pigments.iter().position(|q| q == p);
                let resp = ui.add(swatch_button(p.rgb, 24.0));
                name_button(&resp, &format!("ライブラリの色: {name}"));
                if in_slot.is_some() {
                    let center = resp.rect.right_bottom() - egui::vec2(6.0, 6.0);
                    ui.painter().circle(
                        center,
                        3.0,
                        ui.visuals().selection.stroke.color,
                        (1.0, ui.visuals().extreme_bg_color),
                    );
                }
                let mut hover = format!(
                    "{name}\n沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}",
                    p.density, p.staining, p.granulation, p.mobility
                );
                if let Some(k) = in_slot {
                    hover.push_str(&format!("\n● #{}", k + 1));
                }
                let resp = resp.on_hover_text(hover);
                if resp.clicked() {
                    act = Some(Act::Load(ch, name.clone(), p.clone()));
                }
                resp.context_menu(|ui| {
                    ui.label(egui::RichText::new(name.as_str()).strong());
                    for slot in 0..pigment::PIGMENT_COUNT {
                        let label = if slot == ch {
                            format!("スロット #{} に入れる(選択中)", slot + 1)
                        } else {
                            format!("スロット #{} に入れる", slot + 1)
                        };
                        if ui.button(label).clicked() {
                            act = Some(Act::Load(slot, name.clone(), p.clone()));
                        }
                    }
                    ui.separator();
                    // 1クリック誤爆を防ぐためサブメニューの確認ボタン経由
                    ui.menu_button("この色を削除", |ui| {
                        ui.label("元に戻せません");
                        if ui
                            .add(danger_button(format!("「{name}」を削除する")))
                            .clicked()
                        {
                            act = Some(Act::Delete(name.clone()));
                        }
                    });
                });
            }
        });
        match act {
            Some(Act::Load(slot, name, p)) => {
                self.keep_previous_palette();
                self.studio.set_pigment(slot, p);
                self.status_msg = Some(format!("スロット #{} ← {name}", slot + 1));
            }
            Some(Act::Delete(name)) => {
                self.status_msg = Some(match store::pigments::delete(&name) {
                    Ok(()) => {
                        self.palette_ui.pigment_cache = store::pigments::load_all();
                        format!("色「{name}」を削除しました")
                    }
                    Err(e) => e,
                });
            }
            None => {}
        }
    }

    /// 名前欄=「いま使っているパレットの保存名」: 読込で名前が入り、編集すると「変更あり」が
    /// 出て、[保存] 一発で上書きできる
    #[expect(clippy::too_many_lines)]
    fn palette_file_section(&mut self, ui: &mut egui::Ui) {
        let current_name = self.palette_ui.store.name.trim().to_owned();
        let saved = self
            .palette_ui
            .palette_cache
            .iter()
            .find(|(n, _)| *n == current_name)
            .map(|(_, pal)| pal);
        ui.horizontal(|ui| {
            ui.strong("パレット(4色一式)");
            match saved {
                Some(pal) if pal == self.studio.palette() => {
                    ui.label(egui::RichText::new("保存済み").weak().small());
                }
                Some(_) => {
                    ui.label(
                        egui::RichText::new("変更あり")
                            .color(ui.visuals().warn_fg_color)
                            .small(),
                    );
                }
                None if !current_name.is_empty() => {
                    ui.label(egui::RichText::new("未保存").weak().small());
                }
                None => {}
            }
        });

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.palette_ui.store.name)
                    .hint_text("パレット名")
                    .desired_width(120.0),
            )
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "パレット名")
            });
            let name = self.palette_ui.store.name.trim().to_owned();
            let save = ui.add_enabled(!name.is_empty(), egui::Button::new("保存"));
            name_button(&save, "パレットを保存");
            if save.clicked() {
                match self.palette_ui.store.sanitize_input() {
                    // 読み込んだパレットを直して保存し直すのは確認しない
                    Ok(name)
                        if name != self.palette_ui.loaded
                            && self
                                .palette_ui
                                .palette_cache
                                .iter()
                                .any(|(n, _)| *n == name) =>
                    {
                        self.ask_overwrite(Overwrite::Palette(name));
                    }
                    Ok(name) => self.save_palette(&name),
                    Err(e) => self.status_msg = Some(e),
                }
            }
            let reload = ui.button("↻").on_hover_text("一覧を再読込");
            name_button(&reload, "パレットの一覧を再読込");
            if reload.clicked() {
                self.palette_ui.palette_cache = store::palettes::load_all();
            }
        });

        if self.palette_ui.palette_cache.is_empty() {
            ui.label(egui::RichText::new("まだありません").weak().small());
        }
        enum Act {
            Load(String, pigment::Palette),
            Delete(String),
        }
        let mut act: Option<Act> = None;
        for (name, pal) in &self.palette_ui.palette_cache {
            ui.horizontal(|ui| {
                let load = ui.button("読込");
                name_button(&load, &format!("読込: {name}"));
                if load.clicked() {
                    act = Some(Act::Load(name.clone(), pal.clone()));
                }
                palette_chips(ui, pal);
                if *name == current_name {
                    ui.label(egui::RichText::new(name.as_str()).strong());
                } else {
                    ui.label(name.as_str());
                }
                let more = ui.menu_button("…", |ui| {
                    ui.menu_button("このパレットを削除", |ui| {
                        ui.label("元に戻せません");
                        if ui
                            .add(danger_button(format!("「{name}」を削除する")))
                            .clicked()
                        {
                            act = Some(Act::Delete(name.clone()));
                        }
                    });
                });
                name_button(&more.response, &format!("操作: {name}"));
            });
        }
        match act {
            Some(Act::Load(name, pal)) => {
                self.keep_previous_palette();
                self.studio.set_palette(pal);
                // 以降このパレットが「変更あり」判定と上書き保存の基準になる
                self.palette_ui.store.name = name.clone();
                self.palette_ui.loaded = name.clone();
                self.status_msg = Some(format!("パレット読込: {name}"));
            }
            Some(Act::Delete(name)) => {
                self.status_msg = Some(match store::palettes::delete(&name) {
                    Ok(()) => {
                        self.palette_ui.palette_cache = store::palettes::load_all();
                        format!("パレット「{name}」を削除しました")
                    }
                    Err(e) => e,
                });
            }
            None => {}
        }

        self.previous_palette_button(ui);
        if ui.button("既定のパレットに戻す").clicked() {
            self.keep_previous_palette();
            self.studio.set_palette(pigment::Palette::default_palette());
            self.palette_ui.store.name.clear();
            self.palette_ui.loaded.clear();
            self.status_msg = Some("既定のパレットに戻しました".to_owned());
        }
    }
}
