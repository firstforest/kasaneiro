//! 調整パラメータ(乾燥・筆・筆圧・味付け。既定で畳む)・診断表示・シミュ制御(H6)をまとめた開発モードのセクション。

use crate::app::PaintApp;
use eframe::egui;

/// デバッグ表示モード(H4)。値は SimParams::display_mode / display.wgsl の分岐と対応。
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
    /// 制作者向けの調整・診断・シミュ制御(F10)。開発モード時のみ tool_panel から呼ぶ。
    /// 通常ユーザーが使う PNG 書き出し・新規キャンバス・全部消すは上部ファイルメニュー(file_menu)にある。
    /// 見出しは開発者が見るので M2/M1.5 等の対応はコメント側に残す
    pub(in crate::app) fn tuning_dev_panel(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        // 乾燥・筆・筆圧・物理シミュの内部係数は制作者の味付け用ノブ。通常の描画では触らないため
        // 既定で畳んでおく(パラメータ調整は制作者側の作業。普段はプリセットに封じ込める)
        egui::CollapsingHeader::new("調整パラメータ(味付け)")
            .default_open(false)
            .show(ui, |ui| {
                // 乾燥 (M2)
                ui.heading("乾燥");
                ui.add(
                    egui::Slider::new(&mut self.params.dry_shift, 0.0..=1.5)
                        .text("乾燥シフト(<1で乾くと薄く)"),
                );
                ui.add(egui::Slider::new(&mut self.params.rewet_water, 0.0..=2.0).text("再湿潤の水量"));
                ui.add(
                    egui::Slider::new(&mut self.params.dry_gran, 0.0..=1.0)
                        .text("焼き込み粒状感ゲート(凹部に濃く)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.dry_edge, 0.0..=2.0)
                        .text("焼き込みエッジダークニング(縁バンド幅は M1d の値を共用)"),
                );

                // 筆の濃さの基準量。普段の濃淡は色を取る長さと水で作るので、通常 UI には出さない
                ui.separator();
                ui.heading("筆");
                ui.add(
                    egui::Slider::new(&mut self.params.brush_pigment, 0.0..=1.0).text("色1回分の顔料量"),
                )
                .on_hover_text("色スウォッチを1回押したときに筆へ入る顔料の基準量(濃さ ×1.0 の濃さ)");
                ui.add(
                    egui::Slider::new(&mut self.params.brush_refill_time, 0.0..=2.0)
                        .text("腹から穂先へ送る時間")
                        .suffix(" 秒"),
                )
                .on_hover_text(
                    "腹が穂先より濡れていれば、濡れ具合の差をこの時間で約 6 割詰める(腹 → 穂先の一方向)。\
                     短いほど速く描いても穂先が乾きにくく、吸った色は腹へは戻らない。0 = 送らない",
                );
                ui.add(
                    egui::Slider::new(&mut self.params.brush_exchange, 0.0..=1.0).text("受け渡しの速さ"),
                )
                .on_hover_text(
                    "1回の筆跡で、筆と紙の濡れ具合の差のこの割合だけ水が動く(筆が濡れていれば紙へ出て、\
                         紙が濡れていれば筆が吸う)。上げるほど1回なぞるだけで紙が筆の濡れ具合に近づく",
                );
                ui.add(egui::Slider::new(&mut self.params.brush_contact, 0.0..=3.0).text("濡れた所へのにじみ込み"))
                    .on_hover_text(
                        "濡れた紙に触れている間、筆の色水が紙の色水より濃ければ、水と別に顔料が紙へ移る強さ。\
                         水の少ない濃い筆を濡れた所に置いても色がにじみ込む(たらし込み)。乾いた紙には効かない。0 = 移らない",
                    );

                // 筆圧 (M1.5)
                ui.separator();
                ui.heading("筆圧");
                match self.pen.last_pressure() {
                    Some(p) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(64, 160, 64),
                            format!("ペン接地中(筆圧 {p:.2})"),
                        );
                    }
                    None => {
                        ui.label("ペンでキャンバスに触れると筆圧が表示されます(マウスは 1.0 固定)");
                    }
                }
                ui.add(
                    egui::Slider::new(&mut self.params.pressure_radius, 0.0..=1.0).text("筆圧→半径の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.pressure_water, 0.0..=1.0).text("筆圧→水量の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.pressure_pigment, 0.0..=1.0)
                        .text("筆圧→顔料量の効き"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.pressure_gamma, 0.25..=4.0)
                        .logarithmic(true)
                        .text("応答カーブ γ(>1で軽いタッチが細く)"),
                );

                ui.separator();
                ui.heading("水シミュレーション (M1a)");
                ui.add(egui::Slider::new(&mut self.params.dt, 0.05..=1.0).text("時間刻み dt"));
                ui.add(
                    egui::Slider::new(&mut self.params.accel, 0.0..=4.0)
                        .text("移流強度(勾配→加速)"),
                );
                ui.add(egui::Slider::new(&mut self.params.damping, 0.0..=0.5).text("速度減衰"));
                ui.add(egui::Slider::new(&mut self.params.xi, 0.0..=0.5).text("発散緩和 ξ"));
                ui.add(
                    egui::Slider::new(&mut self.params.relax_iters, 1..=50).text("緩和反復回数"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.vel_max, 0.1..=2.0).text("速度上限 (CFL)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.advect_sharp, 0.0..=1.0)
                        .text("移流の補正(0=ぼける / 1=MacCormack)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.wet_expand, 0.0..=0.5)
                        .text("にじみ拡張(0=固定マスク)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.wick_bare, 0.0..=1.0)
                        .text("白い紙への染み込み(0=色のある所だけ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.wick_ref, 0.005..=0.5)
                        .logarithmic(true)
                        .text("染み込みが最大になる沈着量"),
                );

                ui.separator();
                ui.heading("顔料 (M1b)");
                ui.add(
                    egui::Slider::new(&mut self.params.pigment_diffuse, 0.0..=1.0)
                        .text("拡散率(にじみの速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.diffuse_iters, 0..=32)
                        .text("拡散反復回数(速いにじみはこちらで)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.deposit_rate, 0.0..=0.5)
                        .text("吸着率(沈着の速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.lift_rate, 0.0..=0.5)
                        .text("脱着率(再浮遊の速さ)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.evap_rate, 0.0..=0.05)
                        .logarithmic(true)
                        .text("蒸発率"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.pigment_density, 0.5..=10.0)
                        .logarithmic(true)
                        .text("発色の濃さ(濃度→被覆率)"),
                );

                // 広がり・馴染み関連の性格パラメータ(毛細管拡散・水依存 γ・吸着カーブ)は
                // WGSL 定数(docs/note/05。ホットリロードで再調整可)

                ui.separator();
                ui.heading("紙・エッジ (M1d)");
                ui.add(
                    egui::Slider::new(&mut self.params.paper_amp, 0.0..=1.0)
                        .text("紙ハイト振幅(谷へ流す)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.paper_gran, 0.0..=1.0)
                        .text("粒状化(凹部に沈着)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.paper_wet, 0.0..=1.0)
                        .text("にじみ縁の紙目変調"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.paper_drift, 0.0..=8.0)
                        .text("紙の谷への寄り(γ と乗算)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.mix_mottle, 0.0..=4.0)
                        .text("混ざりムラ(全顔料)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.edge_eta, 0.0..=0.2)
                        .text("エッジダークニング η(0=無効)"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.edge_radius, 1..=8)
                        .text("縁バンド幅(ぼかし半径)"),
                );
            });

        // 診断表示(H4): デバッグ用ヒートマップ。通常描画は「通常」モード固定で十分なので畳む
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
                    .selected_text(mode_label(self.params.display_mode))
                    .show_ui(ui, |ui| {
                        for (value, label) in DISPLAY_MODES {
                            ui.selectable_value(&mut self.params.display_mode, value, label);
                        }
                    });
                ui.add(
                    egui::Slider::new(&mut self.params.display_gain, 0.1..=10.0)
                        .logarithmic(true)
                        .text("表示ゲイン"),
                );
                ui.add(
                    egui::Slider::new(&mut self.params.edge_aa, 0.0..=1.0)
                        .text("色の縁のアンチエイリアス"),
                );

                ui.separator();
                ui.label("アクティブタイル (M6)");
                let mut active = self.params.active_tiles != 0;
                if ui
                    .checkbox(&mut active, "アクティブタイル最適化(濡れ面積に比例)")
                    .on_hover_text(
                        "濡れているタイル+ブラシ近傍だけシミュレーションを走らせる。\
                         オフにすると全面計算に戻る(A/B・不具合時の退避)。\
                         「アクティブタイル」表示モードで計算中の範囲を確認できる",
                    )
                    .changed()
                {
                    self.params.active_tiles = active as u32;
                }
            });

        // 制御 (H6): シミュ挙動を変える開発ノブ。通常ユーザーには等倍・再生で足りる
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
            .on_hover_text(
                "画面全体(パネル込みの UI レイアウト)を screenshots/ui-latest.png へ上書き保存する。\
                 キャンバスだけの PNG スナップショットと違い、UI の見た目そのものを撮る。\
                 AI が同じパスから最新の UI を読めるので、UI 改善ループで使う",
            )
            .clicked()
        {
            self.request_ui_screenshot(ui.ctx());
        }
    }
}
