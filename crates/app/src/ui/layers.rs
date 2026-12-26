//! 左パネル上部(スクロール外)のレイヤースタックと合成方式。上から合成順(手前 → 奥)に並べる。

use crate::PaintApp;
use crate::ui::{danger_button, name_button};
use ::tool::ActiveLayer;
use eframe::egui;
use layers::MAX_LAYERS;

/// 値は SimParams::compose_mode / display.wgsl の分岐と対応
const COMPOSE_MODES: [(u32, &str); 2] = [(0, "乗算(重ねて暗く)"), (1, "グレーズ(内側から光る)")];

/// 表示の切り替え。変わったら true。`visible = None` は常時表示で、チェックを無効表示にする
fn visibility_check(ui: &mut egui::Ui, label: &str, visible: Option<&mut bool>) -> bool {
    let enabled = visible.is_some();
    let mut always = true;
    let value = visible.unwrap_or(&mut always);
    let resp = ui
        .add_enabled(enabled, egui::Checkbox::new(value, ""))
        .on_hover_text("表示/非表示")
        .on_disabled_hover_text("常に表示");
    let shown = *value;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            enabled,
            shown,
            format!("表示: {label}"),
        )
    });
    resp.changed()
}

/// `visible = None` は常時表示のレイヤーで、チェックを無効表示にする。
/// 戻り値 = (ラベルがクリックされた, 表示が変わった)
fn layer_row(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    visible: Option<&mut bool>,
) -> (bool, bool) {
    let mut clicked = false;
    let mut vis_changed = false;
    ui.horizontal(|ui| {
        vis_changed = visibility_check(ui, label, visible);
        clicked = ui.selectable_label(selected, label).clicked();
    });
    (clicked, vis_changed)
}

impl PaintApp {
    #[expect(clippy::too_many_lines)]
    pub(crate) fn layer_stack_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("レイヤー");
        ui.separator();

        // 選択は行の描画後にまとめて反映する
        let mut clicked_layer: Option<ActiveLayer> = None;

        let mut vis = self.studio.params().show_highlight != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.studio.tools().active() == ActiveLayer::Highlight,
            "ハイライト(白)",
            Some(&mut vis),
        );
        if changed {
            self.studio.params_mut().show_highlight = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Highlight);
        }

        let mut vis = self.studio.params().show_pen != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.studio.tools().active() == ActiveLayer::Pen,
            "清書(ペン)",
            Some(&mut vis),
        );
        if changed {
            self.studio.params_mut().show_pen = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Pen);
        }

        let mut vis = self.studio.params().show_pencil != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.studio.tools().active() == ActiveLayer::Pencil,
            "下書き(鉛筆)",
            Some(&mut vis),
        );
        if changed {
            self.studio.params_mut().show_pencil = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Pencil);
        }

        let (clicked, _) = layer_row(
            ui,
            self.studio.tools().active() == ActiveLayer::Wet,
            "水彩(乾く前)",
            None,
        );
        if clicked {
            clicked_layer = Some(ActiveLayer::Wet);
        }

        ui.separator();

        let layers = self.studio.dried_layers();
        let count = layers.len();
        ui.label(
            egui::RichText::new(format!("乾いた層 {count}/{MAX_LAYERS} 枚"))
                .weak()
                .small(),
        );
        let active = self.studio.tools().active();
        let mut visibility: Option<(usize, bool)> = None;
        let mut swap: Option<(usize, usize)> = None;
        let mut merge: Option<usize> = None;
        // Vec の末尾=最後に乾かしたもの=最上層
        for k in (0..count).rev() {
            let layer = layers[k];
            let label = format!("乾いた層 {}", layer.slot + 1);
            ui.horizontal(|ui| {
                let mut visible = layer.visible;
                if visibility_check(ui, &label, Some(&mut visible)) {
                    visibility = Some((k, visible));
                }
                if ui
                    .selectable_label(active == ActiveLayer::Dried(k), label.as_str())
                    .clicked()
                {
                    clicked_layer = Some(ActiveLayer::Dried(k));
                }
                let arrow = |ui: &mut egui::Ui, enabled, mark, name: &str| {
                    let button = egui::Button::new(mark).min_size(egui::vec2(24.0, 24.0));
                    let resp = ui.add_enabled(enabled, button).on_hover_text(name);
                    name_button(&resp, &format!("{name}: {label}"));
                    resp.clicked()
                };
                if arrow(ui, k + 1 < count, "⬆", "手前へ") {
                    swap = Some((k, k + 1));
                }
                if arrow(ui, k > 0, "⬇", "奥へ") {
                    swap = Some((k, k - 1));
                }
                let hides = layers[..=k].iter().any(|l| !l.visible);
                let menu = ui.menu_button("統合…", |ui| {
                    ui.label("元に戻せません");
                    if hides {
                        ui.label("非表示の層は消えます");
                    }
                    if ui
                        .add(danger_button("ここから下を下地に統合する"))
                        .clicked()
                    {
                        merge = Some(k + 1);
                        ui.close();
                    }
                });
                name_button(&menu.response, &format!("統合…: {label}"));
            });
        }
        if let Some((a, b)) = swap {
            self.studio.swap_dried_layers(a, b);
        }
        if let Some((k, visible)) = visibility {
            self.studio.set_dried_layer_visible(k, visible);
        }
        if let Some(n) = merge {
            self.studio.merge_dried_layers(n);
        }
        if let Some(layer) = clicked_layer {
            self.select_layer(layer);
        }

        ui.horizontal(|ui| {
            let label = if self.studio.has_base() {
                "下地(統合した層+紙)"
            } else {
                "紙(最下層)"
            };
            visibility_check(ui, label, None);
            ui.label(egui::RichText::new(label).weak());
        });

        ui.separator();
        // 1行に並べると左パネルが広がってキャンバスが狭まるので、パネル幅で折り返す
        ui.horizontal_wrapped(|ui| {
            ui.label("合成:");
            for (value, label) in COMPOSE_MODES {
                ui.selectable_value(&mut self.studio.params_mut().compose_mode, value, label);
            }
        });
    }
}
