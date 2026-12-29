use crate::PaintApp;
use eframe::egui;

/// 値は SimParams::display_mode / display.wgsl の分岐と対応
const DISPLAY_MODES: [(u32, &str); 8] = [
    (0, "通常(顔料を表示)"),
    (1, "水量ヒートマップ"),
    (2, "速度場(色相=方向)"),
    (3, "湿りオーバーレイ(濡れ=青)"),
    (4, "浮遊顔料ヒートマップ"),
    (5, "沈着顔料ヒートマップ"),
    (6, "紙ハイト(白=山)"),
    (7, "アクティブタイル(計算中=緑)"),
];

impl PaintApp {
    #[expect(clippy::too_many_lines)]
    pub(crate) fn tuning_dev_panel(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        egui::CollapsingHeader::new("調整パラメータ(味付け)")
            .default_open(false)
            .show(ui, |ui| {
                ui.heading("乾燥");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().dry_shift, 0.0..=1.5)
                        .text("乾燥シフト(<1で乾くと薄く)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().rewet_water, 0.0..=2.0)
                        .text("再湿潤の水量"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().dry_gran, 0.0..=1.0)
                        .text("焼き込み粒状感ゲート(凹部に濃く)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().dry_edge, 0.0..=2.0)
                        .text("焼き込みエッジダークニング(縁バンド幅は M1d の値を共用)"),
                );

                ui.separator();
                ui.heading("筆");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_pigment, 0.0..=1.0)
                        .text("色1回分の顔料量"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_refill_time, 0.0..=2.0)
                        .text("腹から穂先へ送る時間")
                        .suffix(" 秒"),
                )
                .on_hover_text("短いほど穂先が乾きにくい(0 = 送らない)");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_exchange, 0.0..=1.0)
                        .text("受け渡しの速さ"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().brush_contact, 0.0..=3.0)
                        .text("濡れた所へのにじみ込み"),
                )
                .on_hover_text("水の少ない濃い筆でも、濡れた紙へ色が移る強さ(0 = 移らない)");

                ui.separator();
                ui.heading("筆圧");
                let mouse_pen = || {
                    self.studio
                        .is_painting()
                        .then(crate::input::mouse_pen_pressure)
                        .flatten()
                };
                match self.pen.last_pressure().or_else(mouse_pen) {
                    Some(p) => {
                        ui.colored_label(
                            crate::ui::ok_color(ui),
                            format!("ペン接地中(筆圧 {p:.2})"),
                        );
                    }
                    None => {
                        ui.label("ペン接地なし");
                    }
                }
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pressure_radius, 0.0..=1.0)
                        .text("筆圧→半径の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pressure_water, 0.0..=1.0)
                        .text("筆圧→水量の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pressure_pigment, 0.0..=1.0)
                        .text("筆圧→顔料量の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pressure_gamma, 0.25..=4.0)
                        .logarithmic(true)
                        .text("応答カーブ γ(>1で軽いタッチが細く)"),
                );

                ui.separator();
                ui.heading("水シミュレーション (M1a)");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().dt, 0.05..=1.0)
                        .text("時間刻み dt"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().accel, 0.0..=4.0)
                        .text("移流強度(勾配→加速)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().damping, 0.0..=0.5)
                        .text("速度減衰"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().xi, 0.0..=0.5)
                        .text("発散緩和 ξ"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().relax_iters, 1..=50)
                        .text("緩和反復回数"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().vel_max, 0.1..=2.0)
                        .text("速度上限 (CFL)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().advect_sharp, 0.0..=1.0)
                        .text("移流の補正(0=ぼける / 1=MacCormack)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().wet_expand, 0.0..=0.5)
                        .text("にじみ拡張(0=固定マスク)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().wick_bare, 0.0..=1.0)
                        .text("白い紙への染み込み(0=色のある所だけ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().wick_ref, 0.005..=0.5)
                        .logarithmic(true)
                        .text("染み込みが最大になる沈着量"),
                );

                ui.separator();
                ui.heading("顔料 (M1b)");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pigment_diffuse, 0.0..=1.0)
                        .text("拡散率(にじみの速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().diffuse_iters, 0..=32)
                        .text("拡散反復回数(速いにじみはこちらで)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().deposit_rate, 0.0..=0.5)
                        .text("吸着率(沈着の速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().lift_rate, 0.0..=0.5)
                        .text("脱着率(再浮遊の速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().evap_rate, 0.0..=0.05)
                        .logarithmic(true)
                        .text("蒸発率"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().pigment_density, 0.5..=10.0)
                        .logarithmic(true)
                        .text("発色の濃さ(濃度→被覆率)"),
                );

                ui.separator();
                ui.heading("紙・エッジ (M1d)");
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().paper_amp, 0.0..=1.0)
                        .text("紙ハイト振幅(谷へ流す)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().paper_gran, 0.0..=1.0)
                        .text("粒状化(凹部に沈着)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().paper_wet, 0.0..=1.0)
                        .text("にじみ縁の紙目変調"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().paper_drift, 0.0..=8.0)
                        .text("紙の谷への寄り(γ と乗算)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().mix_mottle, 0.0..=4.0)
                        .text("混ざりムラ(全顔料)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().wet_paths, 0.0..=3.0)
                        .text("染み込みのふぞろい"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().damp_seep, 0.0..=2.0)
                        .text("乾きかけの滲み"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().damp_slow, 0.0..=2.0)
                        .text("乾きかけの混ざりにくさ"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().edge_eta, 0.0..=0.2)
                        .text("エッジダークニング η(0=無効)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().edge_radius, 1..=8)
                        .text("縁バンド幅(ぼかし半径)"),
                );
            });

        egui::CollapsingHeader::new("表示・診断")
            .default_open(false)
            .show(ui, |ui| {
                let mode_label = |mode: u32| {
                    DISPLAY_MODES
                        .iter()
                        .find(|(v, _)| *v == mode)
                        .map_or("?", |(_, label)| *label)
                };
                egui::ComboBox::from_label("表示モード")
                    .selected_text(mode_label(self.studio.params().display_mode))
                    .show_ui(ui, |ui| {
                        for (value, label) in DISPLAY_MODES {
                            ui.selectable_value(
                                &mut self.studio.params_mut().display_mode,
                                value,
                                label,
                            );
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().display_gain, 0.1..=10.0)
                        .logarithmic(true)
                        .text("表示ゲイン"),
                );
                ui.add(
                    egui::Slider::new(&mut self.studio.params_mut().edge_aa, 0.0..=1.0)
                        .text("色の縁のアンチエイリアス"),
                );

                ui.separator();
                ui.label("アクティブタイル (M6)");
                let mut active = self.studio.params().active_tiles != 0;
                if ui
                    .checkbox(&mut active, "アクティブタイル最適化(濡れ面積に比例)")
                    .on_hover_text("オフ = 全面計算")
                    .changed()
                {
                    self.studio.params_mut().active_tiles = active as u32;
                }
            });

        ui.separator();
        ui.heading("シミュレーション制御");
        ui.horizontal(|ui| {
            let pause_label = if self.paused {
                "▶ 再開"
            } else {
                "⏸ 一時停止"
            };
            if ui.button(pause_label).clicked() {
                self.paused = !self.paused;
            }
            if ui
                .add_enabled(self.paused, egui::Button::new("1ステップ"))
                .clicked()
            {
                self.step_once = true;
            }
        });
        ui.add(
            egui::Slider::new(&mut self.steps_per_tick, 1..=8)
                .text("速度倍率")
                .suffix(" ステップ/刻み"),
        );
        if ui
            .button("📷 UI スクショ (AI 用)")
            .on_hover_text("screenshots/ui-latest.png へ上書き保存")
            .clicked()
        {
            self.request_ui_screenshot(ui.ctx());
        }
    }
}
