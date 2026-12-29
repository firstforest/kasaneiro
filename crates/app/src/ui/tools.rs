use crate::PaintApp;
use crate::ui::{danger_button, name_button, swatch_button, tool_button};
use ::brush::load::{self, BrushLoad};
use ::clock::water_level::{TARGET_PERCENT, WaterLevel};
use ::tool::{ActiveLayer, Tool, ToolState, WetTool};
use cue::DryAction;
use eframe::egui;
use keymap::Action;
use layers::DriedLayer;
use lineart::LineLayer;

pub(crate) const SWATCH_WATER: usize = 4;
pub(crate) const SWATCH_WIPE: usize = 5;

const TIME_ROW_HEIGHT: f32 = 28.0;

impl PaintApp {
    pub(crate) fn active_tools_panel(&mut self, ui: &mut egui::Ui) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            match self.studio.tools().active() {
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

    /// 乾いた層は元に戻せないので、確認ボタンを挟む
    fn layer_clear_control(&mut self, ui: &mut egui::Ui) {
        match self.studio.tools().active() {
            ActiveLayer::Dried(index) => {
                ui.menu_button("この層を削除…", |ui| {
                    ui.label("元に戻せません");
                    if ui.add(danger_button("削除する")).clicked() {
                        self.studio.delete_dried_layer(index);
                        ui.close();
                    }
                });
            }
            layer @ (ActiveLayer::Wet
            | ActiveLayer::Pencil
            | ActiveLayer::Pen
            | ActiveLayer::Highlight) => {
                let emptied = layer == ActiveLayer::Wet && !self.studio.history().wet_filled();
                if ui
                    .add_enabled(
                        !self.studio.is_painting() && !emptied,
                        egui::Button::new("このレイヤーをクリア"),
                    )
                    .on_disabled_hover_text("空です")
                    .clicked()
                {
                    self.studio.clear_active_layer();
                }
            }
        }
    }

    /// 「にじみを止めたい瞬間」に間に合うよう、スクロール領域の外に常時表示する。
    /// 元に戻せない「乾かす」は、押し間違えないよう他の2つから離す
    pub(crate) fn dry_controls(&mut self, ui: &mut egui::Ui) {
        const HEIGHT: f32 = 32.0;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let button =
                |label: egui::RichText| egui::Button::new(label).min_size(egui::vec2(0.0, HEIGHT));
            if ui
                .add_enabled(
                    self.studio.history().wet_filled(),
                    button(egui::RichText::new("乾かす(固定)").strong()),
                )
                .on_disabled_hover_text("水彩(乾く前)が空です")
                .on_hover_text(format!(
                    "乾いた層として固定する・元に戻せない({})",
                    keymap::binding(keymap::Action::Dry).chords[0].label()
                ))
                .clicked()
            {
                self.studio.dry(DryAction::Bake);
            }
            ui.add_space(16.0);
            if ui
                .add(button("にじみを止める".into()))
                .on_hover_text("水の動きだけ止める(固定しない)")
                .clicked()
            {
                self.studio.dry(DryAction::Stop);
            }
            if ui.add(button("全体を濡らす".into())).clicked() {
                self.studio.dry(DryAction::Rewet);
            }
        });
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = TIME_ROW_HEIGHT;
            ui.horizontal(|ui| self.fast_forward_and_water_view(ui));
            ui.horizontal(|ui| self.water_level_controls(ui));
        });
    }

    fn fast_forward_and_water_view(&mut self, ui: &mut egui::Ui) {
        let resp = ui.button("⏩ 早送り").on_hover_text(format!(
            "押している間({})",
            keymap::binding(Action::FastForward).chords[0].label()
        ));
        self.fast_forward_button = resp.is_pointer_button_down_on();
        ui.add_space(16.0);
        let mut shown = self.studio.shows_water();
        if ui
            .checkbox(&mut shown, "水位を見る")
            .on_hover_text(keymap::binding(Action::ShowWater).chords[0].label())
            .changed()
        {
            self.studio.show_water(shown);
        }
    }

    fn water_level_controls(&mut self, ui: &mut egui::Ui) {
        let mut percent = self.water_level.percent();
        ui.spacing_mut().slider_width = 90.0;
        let slider = ui.add(
            egui::Slider::new(&mut percent, TARGET_PERCENT)
                .suffix("%")
                .text("水位"),
        );
        if slider.changed() {
            self.water_level = WaterLevel::from_percent(percent);
            self.studio.change_fast_forward_level(self.water_level);
        }
        let label = if self.studio.fast_forward_to().is_some() {
            "⏹ 早送りを止める"
        } else {
            "⏩ この水位まで"
        };
        if ui
            .button(label)
            .on_hover_text(format!(
                "いちばん濡れた所がこの水位になるまで早送り({})",
                keymap::binding(Action::FastForwardToLevel).chords[0].label()
            ))
            .clicked()
        {
            self.toggle_fast_forward_to_level();
        }
    }

    pub(crate) fn toggle_fast_forward_to_level(&mut self) {
        if self.studio.fast_forward_to().is_some() {
            self.studio.stop_fast_forward();
        } else {
            self.studio.start_fast_forward_to(self.water_level);
        }
    }

    pub(crate) fn undo_controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let button = |label| egui::Button::new(label).min_size(egui::vec2(0.0, 32.0));
            if ui
                .add_enabled(self.studio.can_undo(), button("元に戻す"))
                .on_hover_text(keymap::binding(keymap::Action::Undo).chords[0].label())
                .clicked()
            {
                self.studio.undo();
            }
            if ui
                .add_enabled(self.studio.can_redo(), button("やり直し"))
                .on_hover_text(keymap::binding(keymap::Action::Redo).chords[0].label())
                .clicked()
            {
                self.studio.redo();
            }
        });
    }

    pub(crate) fn dev_mode_toggle(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.checkbox(&mut self.dev_mode, "🔧 開発モード");
        self.cue_toggle(ui);
        ui.add_space(4.0);
    }

    /// Web 版は UDP を送れないので出さない
    fn cue_toggle(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let mut on = self.studio.sends_cues();
        if ui.checkbox(&mut on, "🎵 かさねおとへ送る").changed() {
            self.studio.set_sending_cues(on);
        }
    }

    pub(crate) fn wet_palette_panel(&mut self, ui: &mut egui::Ui) {
        if self.studio.tools().active() != ActiveLayer::Wet {
            return;
        }
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.heading("パレット");
            self.brush_gauge(ui);
            self.wet_toolbar(ui);
            ui.horizontal_wrapped(|ui| {
                self.color_edit_button(ui);
                self.eyedropper_control(ui);
            });
            // 皿の上に出すと待機の間だけ皿がずれる
            self.mixpad_panel(ui);
            self.eyedropper_status(ui);
            self.palette_panel(ui);
        });
    }

    fn wet_toolbar(&mut self, ui: &mut egui::Ui) {
        let swatches: Vec<([u8; 3], String)> = self
            .studio
            .palette()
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
        let edited = self.studio.params().brush_channel.min(3) as usize;
        let painting_tool = self.studio.tools().tool() == Tool::Wet(WetTool::Paint);
        ui.horizontal_wrapped(|ui| {
            for (i, (rgb, hover)) in swatches.iter().enumerate() {
                let selected = painting_tool && self.studio.brush().pigment[i] > 0.0;
                let mut button = swatch_button(*rgb, 28.0);
                if selected {
                    button = button.stroke((3.0, ui.visuals().selection.stroke.color));
                }
                let resp = ui.add(button).on_hover_text(format!(
                    "{hover}\n{}",
                    keymap::binding(keymap::Action::TakeColor).chords[i].label()
                ));
                // 画面のテストもこの名前でスウォッチを引く
                let name = format!(
                    "塗る色 {}: {}",
                    i + 1,
                    self.studio.palette().pigments[i].name
                );
                name_button(&resp, &name);
                if selected {
                    separate_selected_frame(ui, resp.rect);
                }
                if i == edited {
                    mark_edited_slot(ui, resp.rect);
                }
                self.swatch_input(ui.ctx(), i, &resp);
                resp.context_menu(|ui| {
                    let pname = self.studio.palette().pigments[i].name.trim().to_owned();
                    ui.label(
                        egui::RichText::new(self.studio.palette().pigments[i].name.as_str())
                            .strong(),
                    );
                    if ui.button("この色をつくる…").clicked() {
                        self.studio.params_mut().brush_channel = i as u32;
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
                self.studio.prepare_brush(BrushLoad::wash);
            }
            // horizontal_wrapped の折返し挙動を壊さないよう、区切りは要素を足さず隙間だけにする
            ui.add_space(8.0);
            self.wet_tool_buttons(ui);
        });
    }

    fn wet_tool_buttons(&mut self, ui: &mut egui::Ui) {
        for wt in WetTool::ALL {
            if wt == WetTool::Paint {
                continue;
            }
            let selected = self.studio.tools().tool() == Tool::Wet(wt);
            if tool_button(ui, selected, wt.label())
                .on_hover_text(wt.hint())
                .clicked()
            {
                self.studio.edit_tools(|t| t.select_wet(wt));
            }
        }
        if tool_button(ui, self.flooding(), "水張り")
            .on_hover_text("囲んだ中を水で濡らす")
            .clicked()
        {
            self.studio.edit_tools(ToolState::toggle_flood);
        }
    }

    pub(crate) fn brush_panel(&mut self, ui: &mut egui::Ui) {
        if self.flooding() {
            ui.heading("水張り");
            ui.add(
                egui::Slider::new(&mut self.studio.params_mut().flood_level, 0.1..=1.0)
                    .custom_formatter(|v, _| format!("{:.0}", v * 100.0))
                    .custom_parser(|s| s.trim().parse::<f64>().ok().map(|v| v / 100.0))
                    .text("張る水位")
                    .suffix("%"),
            );
            return;
        }
        ui.heading("水彩ブラシ");
        ui.add(
            egui::Slider::new(
                &mut self.studio.params_mut().brush_radius,
                1.0..=params::BRUSH_RADIUS_MAX,
            )
            .logarithmic(true)
            .text("太さ")
            .suffix(" px"),
        );
        if self.dev_mode {
            self.brush_tuning(ui);
        }
    }

    fn brush_tuning(&mut self, ui: &mut egui::Ui) {
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().brush_water, 0.0..=2.0).text("水量"),
        );
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().brush_velocity, 0.0..=2.0)
                .text("筆の勢い"),
        )
        .on_hover_text("上げるほど置いた色が流れ出す");
        match self.studio.tools().tool().wet() {
            Some(WetTool::Paint) => {
                let mut auto_refill = self.studio.auto_refill();
                if ui
                    .checkbox(&mut auto_refill, "筆を下ろすたびに含み直す")
                    .on_hover_text("オフ: 前のストロークの残りから続く")
                    .changed()
                {
                    self.studio.set_auto_refill(auto_refill);
                }
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_hold, 0.0..=5000.0)
                        .text("筆の含み")
                        .suffix(" px"),
                )
                .on_hover_text("大きいほど長く塗り続けられる(0 = 減らない)");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_size_hold, 0.0..=2.0)
                        .text("太さと含み"),
                )
                .on_hover_text("1 = 半径に比例 / 0 = 太さによらず同じ長さ");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_tip, 10.0..=1000.0)
                        .text("穂先の大きさ")
                        .suffix(" px"),
                )
                .on_hover_text("小さいほど、吸った色にすぐ染まる");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().paint_pickup, 0.0..=1.0)
                        .text("下の色を溶かす"),
                )
                .on_hover_text("水だけの筆では、ぼかしの強さになる");
            }
            Some(WetTool::Lift) => {
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().lift_strength, 0.0..=1.0)
                        .text("削りの強さ"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().lift_blot, 0.0..=1.0)
                        .text("押さえて吸う"),
                )
                .on_hover_text("上げるほど白く抜ける(0 = 色は周りへ移る)");
            }
            Some(WetTool::Absorb) => {
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().absorb_rate, 0.0..=1.0)
                        .text("吸い取りの強さ"),
                );
            }
            _ => {}
        }
    }

    fn raster_tool_header(&mut self, ui: &mut egui::Ui, kind: LineLayer) {
        let mut selecting = matches!(self.studio.tools().tool(), Tool::Select { .. });
        let mut eraser = matches!(
            self.studio.tools().tool(),
            Tool::Raster { eraser: true, .. }
        );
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
                    self.studio
                        .edit_tools(|t| t.select_line_mode(kind, eraser, selecting));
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
                self.studio
                    .params_mut()
                    .line_radius_mut(kind.line_mode(), eraser),
                params::SimParams::line_radius_range(kind.line_mode(), eraser),
            )
            .logarithmic(true)
            // 桁が増えると行がパネルの幅を越え、キャンバスがずれる。max_decimals は値まで丸め、
            // Ctrl+Alt+ドラッグの小さな増分を消すので使わない
            .custom_formatter(|v, _| format!("{v:.1}"))
            .text(label)
            .suffix(" px"),
        );
    }

    pub(crate) fn pencil_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("下書き鉛筆");
        self.raster_tool_header(ui, LineLayer::Pencil);
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().pencil_strength, 0.0..=1.0)
                .text("濃さ"),
        );
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().pencil_gran, 0.0..=1.0).text("粒状感"),
        );
        ui.separator();
        ui.label("下書き全体");
        self.pencil_color_row(ui);
        let mut opacity = self.studio.params().pencil_opacity;
        let slider = egui::Slider::new(&mut opacity, params::PENCIL_OPACITY_MIN..=1.0);
        if ui.add(slider.text("不透明度")).changed() {
            self.studio.set_pencil_opacity(opacity);
        }
    }

    fn pencil_color_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut rgb = self.studio.params().pencil_rgb();
            let color = ui.color_edit_button_srgb(&mut rgb);
            name_button(&color, "下書きの色");
            if color.changed() {
                self.studio.set_pencil_rgb(rgb);
            }
            ui.label("色");
            let default = params::SimParams::default().pencil_rgb();
            if ui
                .add_enabled(rgb != default, egui::Button::new("グレーに戻す"))
                .clicked()
            {
                self.studio.reset_pencil_color();
            }
        });
    }

    pub(crate) fn pen_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("清書ペン");
        self.raster_tool_header(ui, LineLayer::Pen);
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().pen_strength, 0.0..=1.0).text("濃さ"),
        );
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().pen_smooth, 0.0..=1.0)
                .text("手ぶれ補正"),
        )
        .on_hover_text("上げるほどなめらかになり、ペン先から遅れる");
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().pen_smooth_speed, 0.0..=1.0)
                .text("速い線は弱める"),
        );
        ui.add(egui::Slider::new(&mut self.studio.params_mut().pen_tail, 0.0..=1.0).text("抜き"))
            .on_hover_text("線の終わりを細らせる(手ぶれ補正 0 では効かない)");
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().line_block, 0.0..=1.0)
                .text("線で水を止める"),
        )
        .on_hover_text("0 = 線を越えてにじむ");
    }

    pub(crate) fn highlight_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("ハイライト");
        self.raster_tool_header(ui, LineLayer::Highlight);
        ui.add(
            egui::Slider::new(&mut self.studio.params_mut().highlight_strength, 0.0..=1.0)
                .text("不透明度"),
        );
    }

    pub(crate) fn dried_info_panel(&mut self, ui: &mut egui::Ui, index: usize) {
        let slot = self.studio.dried_layer(index).map(|l| l.slot as usize);
        let recorded = self.studio.dried_layer_palette(index);
        match slot {
            Some(slot) => ui.heading(format!("乾いた層 {}", slot + 1)),
            None => ui.heading("乾いた層"),
        };
        self.dried_density_slider(ui, index);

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
            self.studio.set_pigment(i, rec.pigments[i].clone());
            self.status_msg = Some(format!("層{layer_no}の色{}を取り込みました", i + 1));
        }
        if ui.button("この4色をいまのパレットにする").clicked() {
            self.keep_previous_palette();
            self.studio.set_palette(rec);
            self.palette_ui.store.name.clear();
            self.palette_ui.loaded.clear();
            self.status_msg = Some(format!("層{layer_no}のパレットを取り込みました"));
        }
        self.previous_palette_button(ui);
    }

    fn dried_density_slider(&mut self, ui: &mut egui::Ui, index: usize) {
        let Some(mut density) = self.studio.dried_layer(index).map(|l| l.density) else {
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
            self.studio.set_dried_layer_density(index, density);
        }
    }

    /// 右パネルを隠していても効くよう、ツールバーの描画とは別に毎フレーム呼ぶ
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
            self.studio.prepare_brush(BrushLoad::wash);
        }
    }

    pub(crate) fn keep_taking_picked_color(&mut self, ctx: &egui::Context) {
        let Some(mix) = self.picked_mix else {
            return;
        };
        let (down, held_secs, dt) = ctx.input(|i| {
            let pressed_at = i.pointer.press_start_time().unwrap_or(i.time);
            (i.pointer.primary_down(), i.time - pressed_at, i.stable_dt)
        });
        if down {
            self.studio.keep_taking(mix, held_secs as f32, dt);
        } else {
            self.picked_mix = None;
        }
    }

    /// 押している間は、描いている筆の中身を変えないよう受けない
    fn brush_keys_free(&self, ctx: &egui::Context) -> bool {
        crate::keys_free(self, ctx)
            && self.studio.tools().active() == ActiveLayer::Wet
            && !self.studio.is_painting()
            && !self.mixpad.painting
            && !ctx.input(|i| i.pointer.any_down())
    }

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

    /// idx: 0〜3 = 色、[`SWATCH_WATER`]、[`SWATCH_WIPE`]
    fn take_from_swatch(&mut self, ctx: &egui::Context, idx: usize, first: bool) {
        let dt = ctx.input(|i| i.stable_dt);
        let switch = first
            && ctx.input(|i| crate::keys::mouse_mods(i.modifiers, keymap::Action::SwitchColor));
        self.studio.prepare_brush(|b| match (idx, first) {
            (SWATCH_WATER, true) => b.dip_water(load::DIP_PIGMENT_KEEP),
            (SWATCH_WATER, false) => b.dip_water(BrushLoad::dip_keep(dt)),
            (SWATCH_WIPE, true) => b.wipe(load::WIPE_WATER_KEEP),
            (SWATCH_WIPE, false) => b.wipe(BrushLoad::wipe_keep(dt)),
            (color, true) => {
                if switch {
                    b.clear_pigment();
                }
                b.take_pigment(color as u32, load::TAKE_DOSE);
            }
            (color, false) => b.take_pigment(color as u32, b.dose_while_held(dt)),
        });
        if first && idx < SWATCH_WATER {
            self.studio.params_mut().brush_channel = idx as u32;
        }
    }
}

/// 筆に入っている色の太枠と近い明るさの色でも境目が見えるよう、内側に反対の明るさの線を引く
fn separate_selected_frame(ui: &egui::Ui, rect: egui::Rect) {
    ui.painter().rect_stroke(
        rect.shrink(3.0),
        1.0,
        (1.0, ui.visuals().extreme_bg_color),
        egui::StrokeKind::Inside,
    );
}

/// 筆に入っている色の太枠と区別できるよう、左上の三角にする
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
