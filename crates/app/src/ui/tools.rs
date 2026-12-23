//! 乾燥ボタン・元に戻す(常時表示)と、アクティブレイヤーごとのツールパネル。

use crate::PaintApp;
use ::brush::load::{self, BrushLoad};
use ::tool::{ActiveLayer, Tool, WetTool};
use cue::DryAction;
use eframe::egui;
use gpu::GpuCanvas;
use layers::DriedLayer;
use lineart::LineLayer;

impl PaintApp {
    pub(crate) fn active_tools_panel(&mut self, ui: &mut egui::Ui) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            match self.tools.active() {
                ActiveLayer::Wet => self.brush_panel(ui),
                ActiveLayer::Pencil => self.pencil_panel(ui),
                ActiveLayer::Pen => self.pen_panel(ui),
                ActiveLayer::Highlight => self.highlight_panel(ui),
                ActiveLayer::Dried(index) => self.dried_info_panel(ui, index),
            }
            ui.separator();
            self.layer_clear_control(ui);
        });
    }

    /// 線画・水彩は確認なしで消して Ctrl+Z で戻せる。乾いた層は戻せないので、
    /// サブメニューの確認ボタンを押して層ごと消す
    fn layer_clear_control(&mut self, ui: &mut egui::Ui) {
        match self.tools.active() {
            ActiveLayer::Dried(index) => {
                ui.menu_button("この層を削除…", |ui| {
                    ui.label("元に戻せません");
                    if ui.button("削除する").clicked() {
                        self.delete_dried_layer(index);
                        ui.close();
                    }
                });
            }
            layer @ (ActiveLayer::Wet
            | ActiveLayer::Pencil
            | ActiveLayer::Pen
            | ActiveLayer::Highlight) => {
                let emptied = layer == ActiveLayer::Wet && !self.history.can_clear_wet();
                if ui
                    .add_enabled(
                        !self.painting && !emptied,
                        egui::Button::new("このレイヤーをクリア"),
                    )
                    .on_disabled_hover_text("クリア済み")
                    .clicked()
                {
                    self.clear_active_layer();
                }
            }
        }
    }

    /// 乾燥操作は「にじみを止めたい瞬間」に間に合う必要があるため、スクロール領域の外に常時表示する
    pub(crate) fn dry_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .button(egui::RichText::new("乾かす(固定)").strong())
                .on_hover_text("乾いた層として固定する")
                .clicked()
            {
                // 焼き込み時点のパレットを CPU 側にも記録する(抽出の正典)
                let pal = self.palette.clone();
                log::info!("乾かす(固定)");
                if self.run_canvas_action(move |c, d, q| c.bake_dry(d, q, &pal)) {
                    self.history.wet_dried();
                    self.cues.dry(DryAction::Bake);
                }
            }
            if ui
                .button("にじみを止める")
                .on_hover_text("水の動きだけ止める(固定しない)")
                .clicked()
                && {
                    log::info!("にじみを止める");
                    self.run_canvas_action(|c, d, q| c.fast_dry(d, q))
                }
            {
                self.history.wet_dried();
                self.cues.dry(DryAction::Stop);
            }
            if ui.button("全体を濡らす").clicked() && {
                log::info!("全体を濡らす");
                self.run_canvas_action(|c, d, q| c.rewet(d, q))
            } {
                self.history.wet_rewetted();
                self.cues.dry(DryAction::Rewet);
            }
        });
        ui.weak(format!(
            "⏩ {}",
            keymap::binding(keymap::Action::FastForward).chords[0].label()
        ));
    }

    pub(crate) fn undo_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let can_undo =
                !self.painting && (self.history.can_undo() || self.line_select_changed());
            let can_redo = !self.painting && self.history.can_redo();
            if ui
                .add_enabled(can_undo, egui::Button::new("元に戻す"))
                .on_hover_text(keymap::binding(keymap::Action::Undo).chords[0].label())
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(can_redo, egui::Button::new("やり直し"))
                .on_hover_text(keymap::binding(keymap::Action::Redo).chords[0].label())
                .clicked()
            {
                self.redo();
            }
        });
    }

    /// 誤操作しにくいよう、左パネルの下端へ固定して置く(mod.rs の Panel::bottom)
    pub(crate) fn dev_mode_toggle(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.checkbox(&mut self.dev_mode, "🔧 開発モード");
        self.cue_toggle(ui);
        ui.add_space(4.0);
    }

    pub(crate) fn wet_palette_panel(&mut self, ui: &mut egui::Ui) {
        if self.tools.active() != ActiveLayer::Wet {
            return;
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.heading("パレット");
            self.wet_toolbar(ui);
            ui.horizontal_wrapped(|ui| {
                self.color_edit_button(ui);
                self.eyedropper_control(ui);
            });
            // スポイト待機の表示は皿の下に出す(皿の上に出すと待機の間だけ皿がずれる)
            self.mixpad_panel(ui);
            self.eyedropper_status(ui);
            self.palette_panel(ui);
        });
    }

    #[expect(clippy::too_many_lines)]
    fn wet_toolbar(&mut self, ui: &mut egui::Ui) {
        // 色・水・洗うは筆の中身を作る操作で、押すと塗るツールにもなる
        let swatches: Vec<(egui::Color32, String)> = self
            .palette
            .pigments
            .iter()
            .map(|p| {
                (
                    egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]),
                    format!(
                        "{}\n沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}",
                        p.name, p.density, p.staining, p.granulation, p.mobility
                    ),
                )
            })
            .collect();
        let dt = ui.input(|i| i.stable_dt);
        let painting_tool = self.tools.tool() == Tool::Wet(WetTool::Paint);
        ui.horizontal_wrapped(|ui| {
            for (i, (color, hover)) in swatches.iter().enumerate() {
                let selected = painting_tool && self.brush_load.pigment[i] > 0.0;
                let mut button = egui::Button::new("")
                    .fill(*color)
                    .corner_radius(4.0)
                    .min_size(egui::vec2(28.0, 28.0));
                if selected {
                    button = button.stroke((3.0, ui.visuals().selection.stroke.color));
                }
                let resp = ui.add(button).on_hover_text(hover.clone());
                // 文字のないボタンなので AccessKit の名前を付ける(e2e テストもこの名前でスウォッチを引く)
                let name = format!("塗る色 {}: {}", i + 1, self.palette.pigments[i].name);
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name)
                });
                match self.swatch_press(i, resp.is_pointer_button_down_on()) {
                    Some(true) => {
                        let switch = ui.input(|inp| {
                            crate::keys::mouse_mods(inp.modifiers, keymap::Action::SwitchColor)
                        });
                        self.edit_brush(|b| {
                            if switch {
                                b.clear_pigment();
                            }
                            b.take_pigment(i as u32, load::TAKE_DOSE)
                        });
                        self.after_brush_take();
                        self.params.brush_channel = i as u32;
                    }
                    Some(false) => {
                        self.edit_brush(|b| b.take_pigment(i as u32, load::TAKE_RATE * dt));
                        self.after_brush_take();
                    }
                    None => {}
                }
                // 色をつくるは筆の中身を変えずにスロットだけ選ぶ(編集対象 = brush_channel)
                resp.context_menu(|ui| {
                    let pname = self.palette.pigments[i].name.trim().to_owned();
                    ui.label(egui::RichText::new(self.palette.pigments[i].name.as_str()).strong());
                    if ui.button("この色をつくる…").clicked() {
                        self.params.brush_channel = i as u32;
                        self.palette_ui.color_modal = true;
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            !pname.is_empty(),
                            egui::Button::new("この色をとっておく(ライブラリへ)"),
                        )
                        .on_hover_text("同名は上書き")
                        .clicked()
                    {
                        self.save_pigment_to_library(i);
                    }
                });
            }
            let water = egui::Button::new(
                egui::RichText::new("水").color(egui::Color32::from_rgb(40, 80, 140)),
            )
            .fill(egui::Color32::from_rgb(200, 225, 245))
            .corner_radius(4.0)
            .min_size(egui::vec2(28.0, 28.0));
            let resp = ui
                .add(water)
                .on_hover_text("押している間、色が水に入れ替わる");
            match self.swatch_press(4, resp.is_pointer_button_down_on()) {
                Some(true) => {
                    self.edit_brush(|b| b.dip_water(load::DIP_KEEP));
                    self.after_brush_take();
                }
                Some(false) => {
                    self.edit_brush(|b| b.dip_water(BrushLoad::dip_keep(dt)));
                    self.after_brush_take();
                }
                None => {}
            }
            let resp = ui
                .add(egui::Button::new("拭う").min_size(egui::vec2(0.0, 28.0)))
                .on_hover_text("押している間、水だけ減る");
            match self.swatch_press(5, resp.is_pointer_button_down_on()) {
                Some(true) => {
                    self.edit_brush(|b| b.wipe(load::WIPE_KEEP));
                    self.after_brush_take();
                }
                Some(false) => {
                    self.edit_brush(|b| b.wipe(BrushLoad::wipe_keep(dt)));
                    self.after_brush_take();
                }
                None => {}
            }
            if ui
                .add(egui::Button::new("洗う").min_size(egui::vec2(0.0, 28.0)))
                .on_hover_text("水も色も落とす")
                .clicked()
            {
                self.edit_brush(BrushLoad::wash);
                self.after_brush_take();
            }
            // horizontal_wrapped の折返し挙動を壊さないよう、区切りは要素を足さず隙間だけにする
            ui.add_space(8.0);
            // Paint はスウォッチ側で出すので飛ばす。高さ 28px は色スウォッチと揃える
            for wt in WetTool::ALL {
                if wt == WetTool::Paint {
                    continue;
                }
                let selected = self.tools.tool() == Tool::Wet(wt);
                let mut button = egui::Button::new(wt.label()).min_size(egui::vec2(0.0, 28.0));
                if selected {
                    button = button
                        .fill(ui.visuals().selection.bg_fill)
                        .stroke((3.0, ui.visuals().selection.stroke.color));
                }
                if ui.add(button).on_hover_text(wt.hint()).clicked() {
                    self.edit_tools(|t| t.select_wet(wt));
                }
            }
        });
    }

    pub(crate) fn brush_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("水彩ブラシ");
        if self.tools.tool() == Tool::Wet(WetTool::Paint) {
            self.brush_load_view(ui);
        }
        ui.add(
            egui::Slider::new(
                &mut self.params.brush_radius,
                1.0..=params::BRUSH_RADIUS_MAX,
            )
            .logarithmic(true)
            .text("太さ")
            .suffix(" px"),
        );
        ui.add(egui::Slider::new(&mut self.params.brush_water, 0.0..=2.0).text("水量"));
        ui.add(egui::Slider::new(&mut self.params.brush_velocity, 0.0..=2.0).text("筆の勢い"))
            .on_hover_text("上げるほど置いた色が流れ出す");
        match self.tools.tool().wet() {
            Some(WetTool::Paint) => {
                ui.checkbox(&mut self.auto_refill, "筆を下ろすたびに含み直す")
                    .on_hover_text("オフ: 前のストロークの残りから続く");
                ui.add(
                    egui::Slider::new(&mut self.params.brush_hold, 0.0..=5000.0)
                        .text("筆の大きさ")
                        .suffix(" px"),
                )
                .on_hover_text("大きいほど長く塗り続けられる(0 = 減らない)");
                ui.add(
                    egui::Slider::new(&mut self.params.brush_size_hold, 0.0..=2.0)
                        .text("太さと含み"),
                )
                .on_hover_text("1 = 半径に比例 / 0 = 太さによらず同じ長さ");
                ui.add(
                    egui::Slider::new(&mut self.params.brush_tip, 10.0..=1000.0)
                        .text("穂先の大きさ")
                        .suffix(" px"),
                )
                .on_hover_text("小さいほど、吸った色にすぐ染まる");
                ui.add(
                    egui::Slider::new(&mut self.params.paint_pickup, 0.0..=1.0)
                        .text("下の色を溶かす"),
                )
                .on_hover_text("水だけの筆では、ぼかしの強さになる");
            }
            Some(WetTool::Lift) => {
                ui.add(
                    egui::Slider::new(&mut self.params.lift_strength, 0.0..=1.0).text("削りの強さ"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.lift_blot, 0.0..=1.0).text("押さえて吸う"),
                )
                .on_hover_text("上げるほど白く抜ける(0 = 色は周りへ移る)");
            }
            Some(WetTool::Absorb) => {
                ui.add(
                    egui::Slider::new(&mut self.params.absorb_rate, 0.0..=1.0)
                        .text("吸い取りの強さ"),
                );
            }
            _ => {}
        }
    }

    /// 描く / 消しゴム / 範囲選択の切り替え。
    /// 太さは描くときと消しゴムで別に持つので、スライダーはいま使っている方を動かす
    fn raster_tool_header(&mut self, ui: &mut egui::Ui, kind: LineLayer) {
        let mut eraser = match self.tools.tool() {
            Tool::Raster { eraser, .. } => eraser,
            Tool::Wet(_) | Tool::Select { .. } => self.tools.eraser(),
        };
        let mut selecting = matches!(self.tools.tool(), Tool::Select { .. });
        let before = (eraser, selecting);
        if ui
            .checkbox(&mut eraser, "消しゴム")
            .on_hover_text(keymap::binding(keymap::Action::HoldErase).chords[0].label())
            .changed()
        {
            selecting = false;
        }
        ui.toggle_value(&mut selecting, "範囲選択")
            .on_hover_text("ドラッグで囲む");
        if (eraser, selecting) != before {
            self.edit_tools(|t| t.select_line_mode(kind, eraser, selecting));
        }
        let label = if eraser {
            "消しゴムの太さ"
        } else {
            "太さ"
        };
        ui.add(
            egui::Slider::new(
                self.params.line_radius_mut(kind.line_mode(), eraser),
                1.0..=params::LINE_RADIUS_MAX,
            )
            .text(label)
            .suffix(" px"),
        );
    }

    pub(crate) fn pencil_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("下書き鉛筆");
        self.raster_tool_header(ui, LineLayer::Pencil);
        ui.add(egui::Slider::new(&mut self.params.pencil_strength, 0.0..=1.0).text("濃さ"));
        ui.add(egui::Slider::new(&mut self.params.pencil_gran, 0.0..=1.0).text("粒状感"));
        self.line_history_status(ui);
    }

    pub(crate) fn pen_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("清書ペン");
        self.raster_tool_header(ui, LineLayer::Pen);
        ui.add(egui::Slider::new(&mut self.params.pen_strength, 0.0..=1.0).text("濃さ"));
        ui.add(egui::Slider::new(&mut self.params.pen_smooth, 0.0..=1.0).text("手ぶれ補正"))
            .on_hover_text("上げるほどなめらかになり、ペン先から遅れる");
        ui.add(
            egui::Slider::new(&mut self.params.pen_smooth_speed, 0.0..=1.0)
                .text("速さで補正を弱める"),
        );
        ui.add(egui::Slider::new(&mut self.params.pen_tail, 0.0..=1.0).text("抜き"))
            .on_hover_text("線の終わりを細らせる(手ぶれ補正 0 では効かない)");
        ui.add(
            egui::Slider::new(&mut self.params.line_block, 0.0..=1.0)
                .text("ペン線の透水率(水の境界)"),
        )
        .on_hover_text("上げるほど、線の外へ水がはみ出さない");
        self.line_history_status(ui);
    }

    pub(crate) fn highlight_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("ハイライト");
        self.raster_tool_header(ui, LineLayer::Highlight);
        ui.add(egui::Slider::new(&mut self.params.highlight_strength, 0.0..=1.0).text("不透明度"));
        self.line_history_status(ui);
    }

    pub(crate) fn dried_info_panel(&mut self, ui: &mut egui::Ui, index: usize) {
        // slot 解決と記録時パレットの clone は renderer.read() の間に済ませる
        // (取り込みの apply_palette は renderer.write() を取るためロックを跨げない)
        let (slot, recorded) = {
            let renderer = self.render_state.renderer.read();
            let canvas = renderer.callback_resources.get::<GpuCanvas>();
            let slot = canvas
                .and_then(|c| c.layers().get(index))
                .map(|l| l.slot as usize);
            let recorded = canvas.and_then(|c| c.layers().palette_of(index).cloned());
            (slot, recorded)
        };
        match slot {
            Some(slot) => ui.heading(format!("乾いた層 {}", slot + 1)),
            None => ui.heading("乾いた層"),
        };
        self.dried_density_slider(ui, index);

        // 読込時正規化により通常 recorded は常に Some だが、不変条件が崩れたときの破綻検知を兼ねて
        // None も明示する
        ui.separator();
        let Some(rec) = recorded else {
            ui.label(egui::RichText::new("この層のパレット記録はありません").weak());
            return;
        };
        let layer_no = slot.unwrap_or(0) + 1;
        ui.label("描いたときの4色");
        let mut pick = None;
        ui.horizontal(|ui| {
            for (i, p) in rec.pigments.iter().enumerate() {
                let button = egui::Button::new("")
                    .fill(egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]))
                    .corner_radius(4.0)
                    .min_size(egui::vec2(24.0, 24.0));
                if ui
                    .add(button)
                    .on_hover_text(format!(
                        "{}\n沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}\n→ #{}",
                        p.name,
                        p.density,
                        p.staining,
                        p.granulation,
                        p.mobility,
                        i + 1
                    ))
                    .clicked()
                {
                    pick = Some(i);
                }
            }
        });
        if let Some(i) = pick {
            self.palette.pigments[i] = rec.pigments[i].clone();
            self.apply_palette();
            self.status_msg = Some(format!("層{layer_no}の色{}を取り込みました", i + 1));
        }
        if ui.button("この4色をいまのパレットにする").clicked() {
            self.palette = rec.clone();
            self.apply_palette();
            self.status_msg = Some(format!("層{layer_no}のパレットを取り込みました"));
        }
    }

    /// 合成時に顔料濃度へ掛けるだけなので、いつでも 1 に戻せる
    fn dried_density_slider(&mut self, ui: &mut egui::Ui, index: usize) {
        let mut renderer = self.render_state.renderer.write();
        let Some(canvas) = renderer.callback_resources.get_mut::<GpuCanvas>() else {
            return;
        };
        let Some(mut density) = canvas.layers().get(index).map(|l| l.density) else {
            return;
        };
        let mut changed = false;
        ui.horizontal(|ui| {
            changed |= ui
                .add(egui::Slider::new(&mut density, DriedLayer::DENSITY_RANGE).text("濃さ"))
                .changed();
            if ui
                .add_enabled(density != 1.0, egui::Button::new("1 に戻す"))
                .clicked()
            {
                density = 1.0;
                changed = true;
            }
        });
        if changed {
            canvas.set_layer_density(&self.render_state.queue, index, density);
            self.unsaved = true;
            self.backup_stale = true;
        }
    }

    fn line_history_status(&self, ui: &mut egui::Ui) {
        ui.label(format!(
            "線画履歴: {} 件(やり直し {} 件)",
            self.history.line_undo_count(),
            self.history.line_redo_count()
        ));
    }

    /// idx: 0〜3 = 色、4 = 水、5 = 拭う。
    /// Some(true) = 押した瞬間、Some(false) = 押し続けている、None = 押していない
    fn swatch_press(&mut self, idx: usize, down: bool) -> Option<bool> {
        if !down {
            if self.swatch_held == Some(idx) {
                self.swatch_held = None;
            }
            return None;
        }
        let first = self.swatch_held != Some(idx);
        self.swatch_held = Some(idx);
        Some(first)
    }

    pub(crate) fn after_brush_take(&mut self) {
        self.edit_tools(|t| t.select_wet(WetTool::Paint));
        self.brush_refill = self.brush_load;
    }

    /// GPU から読み戻した値なので数フレーム遅れる
    fn brush_load_view(&self, ui: &mut egui::Ui) {
        let load = self.brush_load;
        let tip = load.tip();
        let paper = pigment::PAPER_RGB.map(|c| c * 255.0);
        let shown = match mix::mix_rgb(&self.palette, &tip.pigment) {
            Some(rgb) => {
                // 見本の色の乗り方: 濃さ 1 で 7 割、2 で 9 割ほど
                let t = 1.0 - (-1.2 * load.concentration()).exp();
                let ch = |k: usize| (paper[k] + (rgb[k] as f32 - paper[k]) * t).round() as u8;
                egui::Color32::from_rgb(ch(0), ch(1), ch(2))
            }
            None => egui::Color32::from_rgb(paper[0] as u8, paper[1] as u8, paper[2] as u8),
        };
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        let track = ui.visuals().extreme_bg_color;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 14.0, shown);
                ui.painter()
                    .rect_stroke(rect, 14.0, stroke, egui::StrokeKind::Inside);
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "筆の中身")
                });
                ui.vertical(|ui| {
                    ui.label("筆の状態");
                    ui.label(
                        egui::RichText::new(format!("濃さ ×{:.1}", load.concentration()))
                            .weak()
                            .small(),
                    );
                });
            });

            // 水はその室が満タン = 1。顔料は色ごとの量を左から積み上げ、上限 PIGMENT_MAX 回分
            for (name, chamber) in [("穂先", tip), ("腹", load.belly())] {
                let water = chamber.water.clamp(0.0, 1.0);
                gauge_row(
                    ui,
                    &format!("{name}の水"),
                    format!("{:.0}%", water * 100.0),
                    stroke,
                    track,
                    |painter, r| {
                        let w = r.width() * water;
                        painter.rect_filled(
                            egui::Rect::from_min_size(r.min, egui::vec2(w, r.height())),
                            3.0,
                            egui::Color32::from_rgb(90, 150, 220),
                        );
                    },
                );
                let total = chamber.pigment_total();
                gauge_row(
                    ui,
                    &format!("{name}の顔料"),
                    if total <= 0.0 {
                        "なし".to_owned()
                    } else {
                        format!("{total:.1}")
                    },
                    stroke,
                    track,
                    |painter, r| {
                        let mut x = r.min.x;
                        for (p, a) in self.palette.pigments.iter().zip(chamber.pigment) {
                            let w = r.width() * (a / load::PIGMENT_MAX).clamp(0.0, 1.0);
                            if w <= 0.0 {
                                continue;
                            }
                            let seg = egui::Rect::from_min_size(
                                egui::pos2(x, r.min.y),
                                egui::vec2(w.min(r.max.x - x), r.height()),
                            );
                            painter.rect_filled(
                                seg,
                                0.0,
                                egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]),
                            );
                            x += w;
                        }
                    },
                );
            }

            let tip_total = tip.pigment_total();
            if tip_total > 0.0 {
                let parts = self
                    .palette
                    .pigments
                    .iter()
                    .zip(tip.pigment)
                    .filter(|(_, a)| *a / tip_total >= 0.05)
                    .map(|(p, a)| format!("{} {:.0}%", p.name, a / tip_total * 100.0))
                    .collect::<Vec<_>>()
                    .join(" + ");
                ui.label(egui::RichText::new(format!("穂先: {parts}")).weak().small());
            }
        });
    }
}

/// draw は枠内(トラック上)に中身を描く
fn gauge_row(
    ui: &mut egui::Ui,
    label: &str,
    value: String,
    stroke: egui::Stroke,
    track: egui::Color32,
    draw: impl FnOnce(&egui::Painter, egui::Rect),
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [56.0, 14.0],
            egui::Label::new(egui::RichText::new(label).small()),
        );
        let width = (ui.available_width() - 48.0).max(40.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 12.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, track);
        draw(painter, rect);
        painter.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Inside);
        ui.label(egui::RichText::new(value).small());
    });
}
