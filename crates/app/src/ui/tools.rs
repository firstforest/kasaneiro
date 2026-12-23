//! 乾燥ボタン・元に戻す(常時表示)と、アクティブレイヤーごとのツールパネル。

use crate::PaintApp;
use ::brush::load::{self, BrushLoad};
use ::tool::{ActiveLayer, Tool, ToolInfo, WetTool};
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
                    ui.label("この乾いた層を消して枠を空けます。元に戻せません");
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
                    .on_hover_text("このレイヤーの中身を全部消す。元に戻す (Ctrl+Z) で戻せる")
                    .on_disabled_hover_text(
                        "クリア済みです。もう一度押すと、元に戻すで消した絵が戻らなくなるため押せません",
                    )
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
                .on_hover_text("定着パス(bake)を走らせて乾燥レイヤーへ焼き込み、湿レイヤーを空にする。色は乾いた層として固定される(M2)")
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
                .on_hover_text("Fast Dry: 色はそのまま、水の動きだけ止める(固定はしない)。浮遊顔料をその場で沈着させ、流れをゼロに")
                .clicked()
                && {
                    log::info!("にじみを止める");
                    self.run_canvas_action(|c, d, q| c.fast_dry(d, q))
                }
            {
                self.history.wet_dried();
                self.cues.dry(DryAction::Stop);
            }
            if ui
                .button("全体を濡らす")
                .on_hover_text("Wet the Layer: キャンバス全面を濡らす(水量は開発モードの「再湿潤の水量」)")
                .clicked()
                && {
                    log::info!("全体を濡らす");
                    self.run_canvas_action(|c, d, q| c.rewet(d, q))
                }
            {
                self.history.wet_rewetted();
                self.cues.dry(DryAction::Rewet);
            }
        });
        // 早送りはキーだけの操作なので、乾かす操作のそばで在りかを知らせる
        ui.weak(format!(
            "F を押している間は時間が{}倍速で進みます",
            ::clock::FAST_FORWARD_SPEED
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
                .on_hover_text("直前の操作を戻す (Ctrl+Z)。水彩は1段、線画は多段")
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(can_redo, egui::Button::new("やり直し"))
                .on_hover_text("取り消しをやり直す (Ctrl+Shift+Z)。対象は線画")
                .clicked()
            {
                self.redo();
            }
        });
    }

    /// 誤操作しにくいよう、左パネルの下端へ固定して置く(mod.rs の Panel::bottom)
    pub(crate) fn dev_mode_toggle(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.checkbox(&mut self.dev_mode, "🔧 開発モード")
            .on_hover_text(
                "味付けスライダー・診断表示・シミュ制御・ストローク記録再生・シェーダー状態を表示/退避する。\
                 通常の描画では off のままで OK",
            );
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
            // スポイト待機の案内は皿の下に出す(皿の上に出すと待機の間だけ皿がずれる)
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
                        "{}を今の筆の色に足す(筆の中で混ざる。水の量はそのまま。押している間、取り続けて濃くなる)\n\
                         Shift+押す: この色に持ち替える(筆の色を捨ててこの色だけにする)\n\
                         沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}\n\
                         右クリック: 色をつくる・ライブラリ保存",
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
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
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
                        .on_hover_text("名前・色・性質を色ライブラリへ保存します(同名は上書き)")
                        .clicked()
                    {
                        self.save_pigment_to_library(i);
                    }
                });
            }
            let water = egui::Button::new(egui::RichText::new("水").color(egui::Color32::from_rgb(40, 80, 140)))
                .fill(egui::Color32::from_rgb(200, 225, 245))
                .corner_radius(4.0)
                .min_size(egui::vec2(28.0, 28.0));
            let resp = ui.add(water).on_hover_text(
                "筆を水に浸す: 色が薄まる。押している間、色が水と入れ替わって抜けていき、\
                 長く押すと透明な水だけの筆になる",
            );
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
                .on_hover_text(
                    "筆を布で拭う: 色はそのままで水だけ減る。押している間減り続け、\
                     水の少ない筆は紙をあまり濡らさず、濃い色を広がらずに置く",
                );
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
                .on_hover_text("筆を洗う: 水も色もすべて落として空の筆にする(リセット)。空の筆は紙に何も置かず、濡れた絵の具をなでると吸い取る。続けて「水」を押すと水だけの筆になる")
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
                let mut button =
                    egui::Button::new(wt.label()).min_size(egui::vec2(0.0, 28.0));
                if selected {
                    button = button
                        .fill(ui.visuals().selection.bg_fill)
                        .stroke((3.0, ui.visuals().selection.stroke.color));
                }
                let hover = if wt == WetTool::Erase {
                    format!(
                        "{}\nE キーを押している間だけ一時的に消すにもできます(ペンタブレットのキーに E を割り当て)",
                        wt.hint()
                    )
                } else {
                    wt.hint().to_owned()
                };
                if ui.add(button).on_hover_text(hover).clicked() {
                    self.edit_tools(|t| t.select_wet(wt));
                }
            }
        });
    }

    pub(crate) fn brush_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("水彩ブラシ");
        // 左パネル幅で折り返さないよう常時表示は short_hint、詳しい説明はホバーに出す
        if let Some(wt) = self.tools.tool().wet() {
            ui.label(egui::RichText::new(wt.short_hint()).weak().small())
                .on_hover_text(wt.hint());
        }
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
            .on_hover_text("初速: ストロークが水に与える初期速度。上げるほど置いた色が流れ出す");
        match self.tools.tool().wet() {
            Some(WetTool::Paint) => {
                ui.checkbox(&mut self.auto_refill, "筆を下ろすたびに含み直す")
                    .on_hover_text(
                        "on: 最後に色・水・洗うで作った中身へ戻してから描き始める。\
                         off: 前のストロークの残りから続き、描くほど減っていく。\
                         乾きかけた筆で濡れた色をなでると、筆がその色を吸って染まる",
                    );
                ui.add(
                    egui::Slider::new(&mut self.params.brush_hold, 0.0..=5000.0)
                        .text("筆の大きさ")
                        .suffix(" px"),
                )
                .on_hover_text(
                    "筆の腹の大きさ。ブラシ半径 16 の筆の満タンの腹だけで乾いた紙をこの長さ塗ると、\
                     腹の水と色が半分になる(太い筆ほど長く塗れる度合いは「太さと含み」)。\
                     腹は穂先へ水を送り続けるので、大きいほど長く塗り続けられる。0=減らない(吸いもしない)",
                );
                ui.add(
                    egui::Slider::new(&mut self.params.brush_size_hold, 0.0..=2.0)
                        .text("太さと含み"),
                )
                .on_hover_text(
                    "太い筆ほど多く含み、長く塗れる度合い。塗れる長さ = 筆の大きさ × (ブラシ半径 ÷ 16)^これ。\
                     1 = 半径に比例(大きいキャンバスで画面上の太さを揃えた筆は、画面上で同じ長さ塗れる)/\
                     0 = 太さによらず同じ長さ",
                );
                ui.add(
                    egui::Slider::new(&mut self.params.brush_tip, 10.0..=1000.0)
                        .text("穂先の大きさ")
                        .suffix(" px"),
                )
                .on_hover_text(
                    "紙に触れる穂先の大きさ(長さの測り方は筆の大きさと同じ)。穂先が濡れていれば紙へ色水が出て、紙のほうが濡れていれば\
                     穂先が水と色を吸う。小さいほど吸った色ですぐ満ち、その色を短く運ぶ。\
                     置いたまま動かさなくても、紙と釣り合うまで色水が流れ出る",
                );
                ui.add(
                    egui::Slider::new(&mut self.params.paint_pickup, 0.0..=1.0)
                        .text("下の色を溶かす"),
                )
                .on_hover_text(
                    "筆が触れた沈着顔料を浮かせて筆の色と混ぜる割合。水だけの筆で\
                     なでるときは、これがぼかしの強さになる。染みつき(ω)が強い色は剥がれず残る",
                );
            }
            Some(WetTool::Lift) => {
                ui.add(
                    egui::Slider::new(&mut self.params.lift_strength, 0.0..=1.0).text("削りの強さ"),
                )
                .on_hover_text("紙に付いた色を水で浮かせる割合。染みつき(ω)が強い色は残る");
                ui.add(
                    egui::Slider::new(&mut self.params.lift_blot, 0.0..=1.0).text("押さえて吸う"),
                )
                .on_hover_text(
                    "浮かせた色を水ごと吸い取る割合。上げるほどその場で白く抜ける。\
                     0 = 浮かせるだけ(色は周りへ移る)",
                );
            }
            Some(WetTool::Absorb) => {
                ui.add(
                    egui::Slider::new(&mut self.params.absorb_rate, 0.0..=1.0)
                        .text("吸い取りの強さ"),
                )
                .on_hover_text(
                    "ひとなでで水と浮いている色を取り除く割合。強く押すほど多く吸う。\
                     紙に沈着した色は残る(剥がしたいときは「削り」)",
                );
            }
            _ => {}
        }
    }

    /// 描く / 消しゴム / 範囲選択の切り替え。
    /// 太さは描くときと消しゴムで別に持つので、スライダーはいま使っている方を動かす
    fn raster_tool_header(&mut self, ui: &mut egui::Ui, kind: LineLayer) {
        ui.label(egui::RichText::new(kind.hint()).weak());
        let mut eraser = match self.tools.tool() {
            Tool::Raster { eraser, .. } => eraser,
            Tool::Wet(_) | Tool::Select { .. } => self.tools.eraser(),
        };
        let mut selecting = matches!(self.tools.tool(), Tool::Select { .. });
        let before = (eraser, selecting);
        if ui
            .checkbox(&mut eraser, "消しゴム")
            .on_hover_text(
                "このレイヤーの線を削る(splat を減算に反転)。消しゴムの太さは描く太さとは別に覚えておく。\nE キーを押している間だけ一時的に消しゴムにもできます(ペンタブレットのキーに E を割り当て)",
            )
            .changed()
        {
            selecting = false;
        }
        ui.toggle_value(&mut selecting, "範囲選択").on_hover_text(
            "ドラッグで囲んだ範囲の線を、四隅で拡大縮小・丸いつまみで回転・内側のドラッグで移動します(このレイヤーだけ)",
        );
        if (eraser, selecting) != before {
            self.edit_tools(|t| t.select_line_mode(kind, eraser, selecting));
        }
        if selecting {
            self.line_select_controls(ui);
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

    /// 確定・取り消しのボタンは選択の枠のそばに出す(lineselect.rs)
    fn line_select_controls(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "ドラッグで範囲を囲む → 四隅で拡大縮小 / 丸いつまみで回転(Shift で 15° 刻み)/ 内側で移動。\n枠の下の「確定」か Enter、範囲の外を押すと確定。「取り消し」か Esc で元に戻す",
            )
            .weak(),
        );
    }

    pub(crate) fn pencil_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("下書き鉛筆");
        self.raster_tool_header(ui, LineLayer::Pencil);
        ui.add(egui::Slider::new(&mut self.params.pencil_strength, 0.0..=1.0).text("濃さ"));
        ui.add(egui::Slider::new(&mut self.params.pencil_gran, 0.0..=1.0).text("粒状感"));
        self.raster_tool_footer(ui);
    }

    pub(crate) fn pen_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("清書ペン");
        self.raster_tool_header(ui, LineLayer::Pen);
        ui.add(egui::Slider::new(&mut self.params.pen_strength, 0.0..=1.0).text("濃さ"))
            .on_hover_text("1本の線の濃さ。別のストロークを重ねた所はさらに濃くなる");
        ui.add(egui::Slider::new(&mut self.params.pen_smooth, 0.0..=1.0).text("手ぶれ補正"))
            .on_hover_text(
                "ゆっくり描くときにペン先の震えを均す強さ。上げるほど線がなめらかになるが、ペン先から少し遅れてついてくる(離すと終点まで追いつく)。0 でも入力点の間は曲線でつなぐ",
            );
        ui.add(
            egui::Slider::new(&mut self.params.pen_smooth_speed, 0.0..=1.0)
                .text("速さで補正を弱める"),
        )
        .on_hover_text(
            "速く描くほど手ぶれ補正を弱めて、線の遅れを減らす。0 = 速さによらず同じ強さ。上げすぎると細かい震えも速さとみなして残る",
        );
        ui.add(egui::Slider::new(&mut self.params.pen_tail, 0.0..=1.0).text("抜き"))
            .on_hover_text(
                "ペンを離したあと、遅れていたペン先が終点へ追いつく区間を細らせる量。速く払うほど長く抜ける。0 = 細らせない(手ぶれ補正 0 だと抜きは出ない)",
            );
        ui.add(
            egui::Slider::new(&mut self.params.line_block, 0.0..=1.0)
                .text("ペン線の透水率(水の境界)"),
        )
        .on_hover_text(
            "清書ペンの線を水の境界にする強さ(M4.5b)。上げるほど、ペンで囲った領域を塗っても水がはみ出さない。0=境界なし。線を跨いでストロークすれば明示的に越えられる",
        );
        self.raster_tool_footer(ui);
    }

    pub(crate) fn highlight_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("ハイライト");
        self.raster_tool_header(ui, LineLayer::Highlight);
        ui.add(egui::Slider::new(&mut self.params.highlight_strength, 0.0..=1.0).text("不透明度"));
        self.raster_tool_footer(ui);
    }

    fn raster_tool_footer(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "※ペンの筆圧で濃さ・太さが変わります(効き具合は開発モードの「筆圧」で調整)",
            )
            .weak()
            .small(),
        );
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
        ui.label("乾いて固定されたため描き足せません(表示・順序は右のレイヤーパネル、濃さは下のスライダーで)。");
        self.dried_density_slider(ui, index);
        ui.label(
            egui::RichText::new(
                "乾いた層の再編集は設計上ありません(乾燥=一方通行)。いじり続けたい層は「乾かす(固定)」の代わりに「にじみを止める」で止めて、固定しない運用にしてください",
            )
            .weak(),
        );

        // 読込時正規化により通常 recorded は常に Some だが、不変条件が崩れたときの破綻検知を兼ねて
        // None も明示する
        ui.separator();
        let Some(rec) = recorded else {
            ui.label(egui::RichText::new("この層のパレット記録はありません").weak());
            return;
        };
        let layer_no = slot.unwrap_or(0) + 1;
        ui.label("この層を描いたときの4色:");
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
                        "{}\n沈みやすさ {:.2} / 染みつき {:.2} / 粒状感 {:.2} / 粒の細かさ {:.2}\nクリックでこの1色をスロット #{} に取り込む",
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
        if ui
            .button("この4色をいまのパレットにする")
            .on_hover_text(
                "この層を描いたときのパレット(名前・性質ごと)へ丸ごと切り替えます。\n今の4色が惜しければ先に水彩レイヤーの「パレット(4色一式)」で保存してください",
            )
            .clicked()
        {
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
                .on_hover_text("この層の顔料の濃さを倍率で変える(1 = 乾かしたときのまま)。下地へ統合するとその値で固まる")
                .changed();
            if ui.add_enabled(density != 1.0, egui::Button::new("1 に戻す")).clicked() {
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
        let shown = match self.palette.mix_rgb(&tip.pigment) {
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
