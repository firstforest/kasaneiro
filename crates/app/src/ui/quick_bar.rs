use crate::PaintApp;
use crate::quick_input::{QuickInput, QuickTarget};
use eframe::egui;
use egui::{Rect, Sense, vec2};
use keymap::{Action, QUICK_KEY_GROUPS, QuickKey};

const BUTTON_WIDTH: f32 = 58.0;
const BUTTON_HEIGHTS: std::ops::RangeInclusive<f32> = 30.0..=48.0;
const GAP: f32 = 4.0;
const BAR_WIDTH: f32 = BUTTON_WIDTH + 2.0 * GAP;
const GROUP_GAP: f32 = 12.0;
const SLIDER_HEIGHTS: std::ops::RangeInclusive<f32> = 96.0..=220.0;
const FONT_SIZE: f32 = 13.0;

impl PaintApp {
    pub(crate) fn quick_bar(&mut self, ui: &mut egui::Ui) {
        if !self.quick_bar_shown {
            ui.ctx().with_plugin(QuickInput::hide);
            return;
        }
        let mut targets = Vec::new();
        let panel = egui::Panel::left("quick_bar")
            .resizable(false)
            .exact_size(BAR_WIDTH)
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(GAP))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, GAP);
                let height = button_height(ui.available_height());
                for group in QUICK_KEY_GROUPS {
                    for (label, key) in *group {
                        let rect = self.quick_key_button(ui, label, *key, height);
                        targets.push((QuickTarget::Key(*key), rect));
                    }
                    ui.add_space(GROUP_GAP);
                }
                targets.push((QuickTarget::BrushSize, self.brush_size_slider(ui)));
            });
        // 開いているメニューやモーダルは左端に重なるので、その間は egui に渡す
        let covered = self.modal_open() || egui::Popup::is_any_open(ui.ctx());
        ui.ctx().with_plugin(|input: &mut QuickInput| {
            if covered {
                input.remove();
            } else {
                input.place(panel.response.rect, targets);
            }
        });
    }

    pub(crate) fn sizing_from_quick_bar(&self, ctx: &egui::Context) -> bool {
        self.can_size_brush() && holds(ctx, QuickTarget::BrushSize)
    }

    /// 帯の分だけ、キャンバスに重ねるものを右へ寄せる
    pub(crate) fn quick_bar_width(&self) -> f32 {
        if self.quick_bar_shown { BAR_WIDTH } else { 0.0 }
    }

    fn can_size_brush(&self) -> bool {
        self.has_brush_size() && !self.studio.is_painting()
    }

    fn has_brush_size(&self) -> bool {
        self.select_target().is_none() && !self.flooding() && !self.studio.tools().drawing_locked()
    }

    /// 描いている間は受け付けないが、一筆ごとに見た目がちらつかないよう無効にはしない
    fn quick_key_enabled(&self, key: QuickKey) -> bool {
        let painting = self.studio.is_painting();
        match key {
            QuickKey::Act(Action::Undo) => painting || self.studio.can_undo(),
            QuickKey::Act(Action::Redo) => painting || self.studio.can_redo(),
            QuickKey::Act(Action::HoldErase) => {
                self.select_target().is_none() && !self.studio.tools().drawing_locked()
            }
            QuickKey::Shift | QuickKey::Act(_) => true,
        }
    }

    fn quick_key_button(&self, ui: &mut egui::Ui, label: &str, key: QuickKey, height: f32) -> Rect {
        let enabled = self.quick_key_enabled(key);
        let target = QuickTarget::Key(key);
        if !enabled {
            ui.ctx()
                .with_plugin(|input: &mut QuickInput| input.unlock(target));
        }
        let held = enabled && holds(ui.ctx(), target);
        let (rect, response) = ui.allocate_exact_size(vec2(BUTTON_WIDTH, height), Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                enabled,
                held,
                format!("ショートカット: {label}"),
            )
        });
        let visuals = ui.visuals();
        let (fill, text) = if held {
            (visuals.selection.bg_fill, visuals.selection.stroke.color)
        } else if enabled {
            (
                visuals.widgets.inactive.weak_bg_fill,
                visuals.widgets.inactive.text_color(),
            )
        } else {
            (
                visuals.disable(visuals.widgets.inactive.weak_bg_fill),
                visuals.disable(visuals.text_color()),
            )
        };
        ui.painter().rect_filled(rect, 6.0, fill);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(FONT_SIZE),
            text,
        );
        rect
    }

    fn brush_size_slider(&mut self, ui: &mut egui::Ui) -> Rect {
        let enabled = self.has_brush_size();
        let changeable = self.can_size_brush();
        let label_height = FONT_SIZE + 6.0;
        let height =
            (ui.available_height() - GAP).clamp(*SLIDER_HEIGHTS.start(), *SLIDER_HEIGHTS.end());
        let (rect, response) = ui.allocate_exact_size(vec2(BUTTON_WIDTH, height), Sense::hover());
        let track = Rect::from_center_size(
            rect.center() - vec2(0.0, label_height / 2.0),
            vec2(6.0, height - label_height - 24.0),
        );
        let held = holds(ui.ctx(), QuickTarget::BrushSize);
        let raised = ui.ctx().with_plugin(QuickInput::take_raised).unwrap_or(0.0);
        let (radius, range) = self.active_radius_mut();
        let (min, max) = (*range.start(), *range.end());
        if changeable && raised != 0.0 {
            *radius = (*radius * (max / min).powf(raised / track.height())).clamp(min, max);
        }
        let radius = *radius;
        response.widget_info(|| {
            egui::WidgetInfo::slider(enabled, f64::from(radius), "ショートカット: 太さ")
        });

        let ratio = (radius / min).ln() / (max / min).ln();
        let knob = track.center_bottom() - vec2(0.0, track.height() * ratio);
        let visuals = ui.visuals();
        let (rail, color) = if !enabled {
            let dim = visuals.disable(visuals.text_color());
            (dim, dim)
        } else if held {
            let selection = &visuals.selection;
            (visuals.widgets.inactive.bg_fill, selection.stroke.color)
        } else {
            let inactive = &visuals.widgets.inactive;
            (inactive.bg_fill, inactive.text_color())
        };
        let painter = ui.painter();
        painter.rect_filled(track, 3.0, rail);
        painter.circle_filled(knob, 11.0, color);
        painter.text(
            rect.center_bottom(),
            egui::Align2::CENTER_BOTTOM,
            radius_label(radius),
            egui::FontId::proportional(FONT_SIZE),
            color,
        );
        rect
    }
}

fn holds(ctx: &egui::Context, target: QuickTarget) -> bool {
    ctx.with_plugin(|input: &mut QuickInput| input.holds(target))
        .unwrap_or(false)
}

fn button_height(available: f32) -> f32 {
    let buttons: usize = QUICK_KEY_GROUPS.iter().map(|group| group.len()).sum();
    let gaps = GAP * (buttons + QUICK_KEY_GROUPS.len() + 1) as f32
        + GROUP_GAP * QUICK_KEY_GROUPS.len() as f32;
    ((available - gaps - SLIDER_HEIGHTS.start()) / buttons as f32)
        .clamp(*BUTTON_HEIGHTS.start(), *BUTTON_HEIGHTS.end())
}

pub(super) fn radius_label(radius: f32) -> String {
    let decimals = usize::from(radius < 10.0);
    format!("{radius:.decimals$} px")
}
