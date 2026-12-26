//! 乾燥ボタン・元に戻す(常時表示)と、アクティブレイヤーごとのツールパネル。

use crate::PaintApp;
use crate::ui::{SWATCH_EDGE, danger_button, name_button, swatch_button, tool_button};
use ::brush::load::{self, BrushLoad};
use ::tool::{ActiveLayer, Tool, WetTool};
use cue::DryAction;
use eframe::egui;
use gpu::GpuCanvas;
use layers::DriedLayer;
use lineart::LineLayer;

pub(crate) const SWATCH_WATER: usize = 4;
pub(crate) const SWATCH_WIPE: usize = 5;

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
                    if ui.add(danger_button("削除する")).clicked() {
                        self.delete_dried_layer(index);
                        ui.close();
                    }
                });
            }
            layer @ (ActiveLayer::Wet
            | ActiveLayer::Pencil
            | ActiveLayer::Pen
            | ActiveLayer::Highlight) => {
                let emptied = layer == ActiveLayer::Wet && !self.history.wet_filled();
                if ui
                    .add_enabled(
                        !self.painting && !emptied,
                        egui::Button::new("このレイヤーをクリア"),
                    )
                    .on_disabled_hover_text("空です")
                    .clicked()
                {
                    self.clear_active_layer();
                }
            }
        }
    }

    /// 乾燥操作は「にじみを止めたい瞬間」に間に合う必要があるため、スクロール領域の外に常時表示する。
    /// 元に戻せない「乾かす」は、押し間違えないよう他の2つから離す
    pub(crate) fn dry_controls(&mut self, ui: &mut egui::Ui) {
        const HEIGHT: f32 = 32.0;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let button =
                |label: egui::RichText| egui::Button::new(label).min_size(egui::vec2(0.0, HEIGHT));
            if ui
                .add_enabled(
                    self.history.wet_filled(),
                    button(egui::RichText::new("乾かす(固定)").strong()),
                )
                .on_disabled_hover_text("水彩(乾く前)が空です")
                .on_hover_text(format!(
                    "乾いた層として固定する・元に戻せない({})",
                    keymap::binding(keymap::Action::Dry).chords[0].label()
                ))
                .clicked()
            {
                self.bake_dry();
            }
            ui.add_space(16.0);
            if ui
                .add(button("にじみを止める".into()))
                .on_hover_text("水の動きだけ止める(固定しない)")
                .clicked()
                && {
                    log::info!("にじみを止める");
                    self.run_canvas_action(|c| c.fast_dry())
                }
            {
                self.history.wet_dried();
                self.cues.dry(DryAction::Stop);
            }
            if ui.add(button("全体を濡らす".into())).clicked() && {
                log::info!("全体を濡らす");
                self.run_canvas_action(|c| c.rewet())
            } {
                self.history.wet_rewetted();
                self.cues.dry(DryAction::Rewet);
            }
        });
        let resp = ui
            .add(egui::Button::new("⏩ 早送り").min_size(egui::vec2(0.0, 28.0)))
            .on_hover_text(format!(
                "押している間({})",
                keymap::binding(keymap::Action::FastForward).chords[0].label()
            ));
        self.fast_forward_button = resp.is_pointer_button_down_on();
    }

    /// 水彩が空なら何もしない(空の層が枠を使わないように)
    pub(crate) fn bake_dry(&mut self) {
        if !self.history.wet_filled() {
            self.usage_refused(usage::Refusal::EmptyWet);
            return;
        }
        // 焼き込み時点のパレットを CPU 側にも記録する(抽出の正典)
        let pal = self.palette.clone();
        log::info!("乾かす(固定)");
        if self.run_canvas_action(move |c| c.bake_dry(&pal)) {
            self.history.wet_baked();
            self.cues.dry(DryAction::Bake);
            // パネルが出ていれば、レイヤーの一覧に層が増えたのが見える
            if self.panels_hidden {
                self.status_msg = Some("乾かしました".to_owned());
            }
        }
    }

    pub(crate) fn undo_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let can_undo =
                !self.painting && (self.history.can_undo() || self.line_select_changed());
            let can_redo = !self.painting && self.history.can_redo();
            let button = |label| egui::Button::new(label).min_size(egui::vec2(0.0, 32.0));
            if ui
                .add_enabled(can_undo, button("元に戻す"))
                .on_hover_text(keymap::binding(keymap::Action::Undo).chords[0].label())
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(can_redo, button("やり直し"))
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

    fn wet_toolbar(&mut self, ui: &mut egui::Ui) {
        // 色・水・洗うは筆の中身を作る操作で、押すと塗るツールにもなる
        let swatches: Vec<([u8; 3], String)> = self
            .palette
            .pigments
            .iter()
            .map(|p| {
                (
                    p.rgb,
                    format!(
                        "{}\n沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}",
                        p.name, p.density, p.staining, p.granulation, p.mobility
                    ),
                )
            })
            .collect();
        let edited = self.params.brush_channel.min(3) as usize;
        let painting_tool = self.tools.tool() == Tool::Wet(WetTool::Paint);
        ui.horizontal_wrapped(|ui| {
            for (i, (rgb, hover)) in swatches.iter().enumerate() {
                let selected = painting_tool && self.brush_load.pigment[i] > 0.0;
                let mut button = swatch_button(*rgb, 28.0);
                if selected {
                    button = button.stroke((3.0, ui.visuals().selection.stroke.color));
                }
                let resp = ui.add(button).on_hover_text(format!(
                    "{hover}\n{}",
                    keymap::binding(keymap::Action::TakeColor).chords[i].label()
                ));
                // 文字のないボタンなので AccessKit の名前を付ける(e2e テストもこの名前でスウォッチを引く)
                let name = format!("塗る色 {}: {}", i + 1, self.palette.pigments[i].name);
                name_button(&resp, &name);
                if selected {
                    separate_selected_frame(ui, resp.rect);
                }
                if i == edited {
                    mark_edited_slot(ui, resp.rect);
                }
                self.swatch_input(ui.ctx(), i, &resp);
                // 色をつくるは筆の中身を変えずにスロットだけ選ぶ(編集対象 = brush_channel)
                resp.context_menu(|ui| {
                    let pname = self.palette.pigments[i].name.trim().to_owned();
                    ui.label(egui::RichText::new(self.palette.pigments[i].name.as_str()).strong());
                    if ui.button("この色をつくる…").clicked() {
                        self.params.brush_channel = i as u32;
                        self.open_color_modal();
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            !pname.is_empty(),
                            egui::Button::new("この色をとっておく(ライブラリへ)"),
                        )
                        .clicked()
                    {
                        self.save_pigment_or_ask(i);
                    }
                });
            }
            let water = egui::Button::new(
                egui::RichText::new("水").color(egui::Color32::from_rgb(40, 80, 140)),
            )
            .fill(egui::Color32::from_rgb(200, 225, 245))
            .corner_radius(4.0)
            .min_size(egui::vec2(28.0, 28.0));
            let resp = ui.add(water).on_hover_text(format!(
                "押している間、色が水に入れ替わる({})",
                keymap::binding(keymap::Action::TakeWater).chords[0].label()
            ));
            self.swatch_input(ui.ctx(), SWATCH_WATER, &resp);
            let resp = ui
                .add(egui::Button::new("拭う").min_size(egui::vec2(0.0, 28.0)))
                .on_hover_text(format!(
                    "押している間、水だけ減る({})",
                    keymap::binding(keymap::Action::WipeBrush).chords[0].label()
                ));
            self.swatch_input(ui.ctx(), SWATCH_WIPE, &resp);
            if ui
                .add(egui::Button::new("洗う").min_size(egui::vec2(0.0, 28.0)))
                .on_hover_text(format!(
                    "水も色も落とす({})",
                    keymap::binding(keymap::Action::WashBrush).chords[0].label()
                ))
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
                if tool_button(ui, selected, wt.label())
                    .on_hover_text(wt.hint())
                    .clicked()
                {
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
                        .text("筆の含み")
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
        let mut selecting = matches!(self.tools.tool(), Tool::Select { .. });
        let mut eraser = matches!(self.tools.tool(), Tool::Raster { eraser: true, .. });
        ui.horizontal(|ui| {
            for (label, mode, hover) in [
                ("描く", (false, false), String::new()),
                (
                    "消しゴム",
                    (true, false),
                    keymap::binding(keymap::Action::HoldErase).chords[0].label(),
                ),
                ("範囲選択", (false, true), "ドラッグで囲む".to_owned()),
            ] {
                let mut resp = tool_button(ui, (eraser, selecting) == mode, label);
                if !hover.is_empty() {
                    resp = resp.on_hover_text(hover);
                }
                if resp.clicked() {
                    (eraser, selecting) = mode;
                    self.edit_tools(|t| t.select_line_mode(kind, eraser, selecting));
                }
            }
        });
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
            // 桁が増えると行がパネルの幅を越え、キャンバスがずれる。max_decimals は値まで丸め、
            // Ctrl+Alt+ドラッグの小さな増分を消す
            .custom_formatter(|v, _| format!("{v:.1}"))
            .text(label)
            .suffix(" px"),
        );
    }

    pub(crate) fn pencil_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("下書き鉛筆");
        self.raster_tool_header(ui, LineLayer::Pencil);
        ui.add(egui::Slider::new(&mut self.params.pencil_strength, 0.0..=1.0).text("濃さ"));
        ui.add(egui::Slider::new(&mut self.params.pencil_gran, 0.0..=1.0).text("粒状感"));
    }

    pub(crate) fn pen_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("清書ペン");
        self.raster_tool_header(ui, LineLayer::Pen);
        ui.add(egui::Slider::new(&mut self.params.pen_strength, 0.0..=1.0).text("濃さ"));
        ui.add(egui::Slider::new(&mut self.params.pen_smooth, 0.0..=1.0).text("手ぶれ補正"))
            .on_hover_text("上げるほどなめらかになり、ペン先から遅れる");
        ui.add(
            egui::Slider::new(&mut self.params.pen_smooth_speed, 0.0..=1.0).text("速い線は弱める"),
        );
        ui.add(egui::Slider::new(&mut self.params.pen_tail, 0.0..=1.0).text("抜き"))
            .on_hover_text("線の終わりを細らせる(手ぶれ補正 0 では効かない)");
        ui.add(egui::Slider::new(&mut self.params.line_block, 0.0..=1.0).text("線で水を止める"))
            .on_hover_text("0 = 線を越えてにじむ");
    }

    pub(crate) fn highlight_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("ハイライト");
        self.raster_tool_header(ui, LineLayer::Highlight);
        ui.add(egui::Slider::new(&mut self.params.highlight_strength, 0.0..=1.0).text("不透明度"));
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
                let resp = ui.add(swatch_button(p.rgb, 28.0));
                name_button(&resp, &format!("描いたときの色 {}: {}", i + 1, p.name));
                if resp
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
            self.keep_previous_palette();
            self.palette.pigments[i] = rec.pigments[i].clone();
            self.apply_palette();
            self.status_msg = Some(format!("層{layer_no}の色{}を取り込みました", i + 1));
        }
        if ui.button("この4色をいまのパレットにする").clicked() {
            self.keep_previous_palette();
            self.palette = rec.clone();
            self.palette_ui.store.name.clear();
            self.palette_ui.loaded.clear();
            self.apply_palette();
            self.status_msg = Some(format!("層{layer_no}のパレットを取り込みました"));
        }
        self.previous_palette_button(ui);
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
            canvas.set_layer_density(index, density);
            self.document.picture_changed();
        }
    }

    /// 色・水・拭う・洗うのキー。右パネルを隠していても効くよう、ツールバーの描画とは別に毎フレーム呼ぶ
    pub(crate) fn handle_brush_keys(&mut self, ctx: &egui::Context) {
        if !crate::takes_input(ctx) {
            return;
        }
        let held = self.held_swatch_key(ctx);
        let first = held != self.swatch_key;
        self.swatch_key = held;
        if let Some(idx) = held {
            self.take_from_swatch(ctx, idx, first);
        } else if self.brush_keys_free(ctx)
            && ctx.input(|i| crate::keys::pressed(i, keymap::Action::WashBrush))
        {
            self.edit_brush(BrushLoad::wash);
            self.after_brush_take();
        }
    }

    /// マウス・ペンで何か押している間は、描いている筆の中身を変えないよう受けない
    fn brush_keys_free(&self, ctx: &egui::Context) -> bool {
        crate::keys_free(self, ctx)
            && self.tools.active() == ActiveLayer::Wet
            && !self.painting
            && !self.mixpad.painting
            && !ctx.input(|i| i.pointer.any_down())
    }

    /// キーで取っている色・水・拭うの番号([`Self::take_from_swatch`] の idx)。
    /// 2つ押していたら先に取り始めた方
    fn held_swatch_key(&self, ctx: &egui::Context) -> Option<usize> {
        use crate::keys::{held, held_chord};
        if !self.brush_keys_free(ctx) {
            return None;
        }
        let held = ctx.input(|i| {
            [
                held_chord(i, keymap::Action::TakeColor),
                held(i, keymap::Action::TakeWater).then_some(SWATCH_WATER),
                held(i, keymap::Action::WipeBrush).then_some(SWATCH_WIPE),
            ]
        });
        held.into_iter()
            .flatten()
            .find(|k| self.swatch_key == Some(*k))
            .or_else(|| held.into_iter().flatten().next())
    }

    fn swatch_input(&mut self, ctx: &egui::Context, idx: usize, resp: &egui::Response) {
        if resp.is_pointer_button_down_on() {
            let first = self.swatch_held != Some(idx);
            self.swatch_held = Some(idx);
            self.take_from_swatch(ctx, idx, first);
        } else if self.swatch_held == Some(idx) {
            self.swatch_held = None;
        }
    }

    /// 筆に取る。押した瞬間(first)は1回分、押し続けている間は時間に応じた量。
    /// idx: 0〜3 = 色、[`SWATCH_WATER`]、[`SWATCH_WIPE`]
    fn take_from_swatch(&mut self, ctx: &egui::Context, idx: usize, first: bool) {
        let dt = ctx.input(|i| i.stable_dt);
        let switch = first
            && ctx.input(|i| crate::keys::mouse_mods(i.modifiers, keymap::Action::SwitchColor));
        self.edit_brush(|b| match (idx, first) {
            (SWATCH_WATER, true) => b.dip_water(load::DIP_KEEP),
            (SWATCH_WATER, false) => b.dip_water(BrushLoad::dip_keep(dt)),
            (SWATCH_WIPE, true) => b.wipe(load::WIPE_KEEP),
            (SWATCH_WIPE, false) => b.wipe(BrushLoad::wipe_keep(dt)),
            (color, true) => {
                if switch {
                    b.clear_pigment();
                }
                b.take_pigment(color as u32, load::TAKE_DOSE);
            }
            (color, false) => b.take_pigment(color as u32, load::TAKE_RATE * dt),
        });
        self.after_brush_take();
        if first && idx < SWATCH_WATER {
            self.params.brush_channel = idx as u32;
        }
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
                    .rect_stroke(rect, 14.0, SWATCH_EDGE, egui::StrokeKind::Inside);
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
                            painter.rect(
                                seg,
                                0.0,
                                egui::Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]),
                                SWATCH_EDGE,
                                egui::StrokeKind::Inside,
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

/// 筆に入っている色の太枠と近い明るさの色でも境目が見えるよう、枠の内側に反対の明るさの線を引く
fn separate_selected_frame(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect.shrink(3.0),
        1.0,
        (1.0, ui.visuals().extreme_bg_color),
        egui::StrokeKind::Inside,
    );
}

/// 「色をつくる」・色ライブラリの対象のスロットの印。筆に入っている色の太枠と区別できるよう、左上の三角にする
fn mark_edited_slot(ui: &egui::Ui, rect: egui::Rect) {
    let corner = rect.min + egui::vec2(3.0, 3.0);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            corner,
            corner + egui::vec2(10.0, 0.0),
            corner + egui::vec2(0.0, 10.0),
        ],
        egui::Color32::WHITE,
        (1.0, egui::Color32::BLACK),
    ));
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
