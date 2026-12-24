//! 左パネル上部(スクロール外)のレイヤースタックと合成方式。上から合成順(手前 → 奥)に並べる。

use crate::PaintApp;
use crate::ui::{danger_button, name_button};
use ::tool::ActiveLayer;
use eframe::egui;
use gpu::GpuCanvas;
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

        // 選択は行の描画後にまとめて反映する(乾燥レイヤーのループが renderer を借りるため)
        let mut clicked_layer: Option<ActiveLayer> = None;

        let mut vis = self.params.show_highlight != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.tools.active() == ActiveLayer::Highlight,
            "ハイライト(白)",
            Some(&mut vis),
        );
        if changed {
            self.params.show_highlight = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Highlight);
        }

        let mut vis = self.params.show_pen != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.tools.active() == ActiveLayer::Pen,
            "清書(ペン)",
            Some(&mut vis),
        );
        if changed {
            self.params.show_pen = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Pen);
        }

        let mut vis = self.params.show_pencil != 0;
        let (clicked, changed) = layer_row(
            ui,
            self.tools.active() == ActiveLayer::Pencil,
            "下書き(鉛筆)",
            Some(&mut vis),
        );
        if changed {
            self.params.show_pencil = vis as u32;
        }
        if clicked {
            clicked_layer = Some(ActiveLayer::Pencil);
        }

        let (clicked, _) = layer_row(
            ui,
            self.tools.active() == ActiveLayer::Wet,
            "水彩(乾く前)",
            None,
        );
        if clicked {
            clicked_layer = Some(ActiveLayer::Wet);
        }

        ui.separator();

        let mut sanitize_to_wet = false;
        let has_base;
        {
            let mut renderer = self.render_state.renderer.write();
            let Some(canvas) = renderer.callback_resources.get_mut::<GpuCanvas>() else {
                return;
            };
            let count = canvas.layers().len();
            // リセット・作品読込で選択中の乾燥レイヤーが消えていたら水彩へ戻す
            if let ActiveLayer::Dried(i) = self.tools.active()
                && i >= count
            {
                sanitize_to_wet = true;
            }
            ui.label(
                egui::RichText::new(format!("乾いた層 {count}/{MAX_LAYERS} 枚"))
                    .weak()
                    .small(),
            );
            let active = self.tools.active();
            let mut visibility: Option<(usize, bool)> = None;
            let mut changed = false;
            let mut swap: Option<(usize, usize)> = None;
            let mut merge: Option<usize> = None;
            // Vec の末尾=最後に乾かしたもの=最上層
            for k in (0..count).rev() {
                let layer = canvas.layers().layers()[k];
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
                    let hides = canvas.layers().layers()[..=k].iter().any(|l| !l.visible);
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
                canvas.swap_layers(a, b);
                self.tools.dried_swapped(a, b);
                changed = true;
            }
            if let Some((k, visible)) = visibility {
                canvas.set_layer_visible(k, visible);
                changed = true;
            }
            if let Some(n) = merge {
                let above = &canvas.layers().layers()[n..];
                let kept: Vec<usize> = above.iter().map(|l| l.slot as usize).collect();
                match canvas.merge_into_base(n) {
                    Ok(()) => {
                        sanitize_to_wet |= self.tools.dried_merged(n);
                        self.cues.ink().keep(&kept);
                        changed = true;
                        self.status_msg = Some(format!("乾いた層 {n} 枚を下地に統合しました"));
                    }
                    Err(e) => self.status_msg = Some(e),
                }
            }
            has_base = canvas.layers().has_base();
            if changed {
                self.unsaved = true;
                self.backup_stale = true;
            }
        }
        if sanitize_to_wet {
            self.select_layer(ActiveLayer::Wet);
        }
        if let Some(layer) = clicked_layer {
            self.select_layer(layer);
        }

        ui.horizontal(|ui| {
            let label = if has_base {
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
                ui.selectable_value(&mut self.params.compose_mode, value, label);
            }
        });
    }
}
