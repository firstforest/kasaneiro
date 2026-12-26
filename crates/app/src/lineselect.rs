use crate::PaintApp;
use crate::input::{PointerEvent, PointerPhase};
use eframe::egui;
use lineart::LineLayer;
use lineart::select::{Grab, Selection};

const HANDLE_HIT_PX: f32 = 12.0;
const HANDLE_HALF_PX: f32 = 4.0;
const ROTATE_OFFSET_PX: f32 = 24.0;
const ROTATE_RADIUS_PX: f32 = 5.0;
const BAR_GAP_PX: f32 = 12.0;
const MIN_SELECT_PX: f32 = 4.0;

fn pos(v: geom::Vec2) -> egui::Pos2 {
    egui::pos2(v.x, v.y)
}

fn texel(v: egui::Vec2) -> geom::Vec2 {
    geom::vec2(v.x, v.y)
}

impl PaintApp {
    pub(crate) fn select_target(&self) -> Option<LineLayer> {
        self.studio.tools().select_target()
    }

    fn rotate_handle(&self, sel: &Selection, rect: egui::Rect) -> (egui::Pos2, egui::Pos2) {
        let root = self.texel_to_screen(pos(sel.top_mid()), rect);
        let center = self.texel_to_screen(pos(sel.dst().center()), rect);
        let out = (root - center).normalized();
        // 枠が潰れて向きが決まらないときは画面の上へ出す
        let out = if out.is_finite() {
            out
        } else {
            egui::vec2(0.0, -1.0)
        };
        (root + out * ROTATE_OFFSET_PX, root)
    }

    fn grab_at(&self, sel: &Selection, at: egui::Pos2, rect: egui::Rect) -> Option<Grab> {
        let corners = sel.corners();
        if let Some(k) = (0..4)
            .find(|&k| self.texel_to_screen(pos(corners[k]), rect).distance(at) <= HANDLE_HIT_PX)
        {
            return Some(Grab::Corner(k));
        }
        let (knob, _) = self.rotate_handle(sel, rect);
        if knob.distance(at) <= HANDLE_HIT_PX {
            return Some(Grab::Rotate);
        }
        sel.contains(texel(self.screen_to_texel(at, rect)))
            .then_some(Grab::Inside)
    }

    pub(crate) fn line_select_keys(&mut self, ctx: &egui::Context) {
        if self.studio.selection().is_none_or(Selection::is_dragging)
            || !crate::keys_free(self, ctx)
        {
            return;
        }
        let (enter, escape) = ctx.input(|i| {
            (
                crate::keys::pressed(i, keymap::Action::ConfirmSelect),
                crate::keys::pressed(i, keymap::Action::Cancel),
            )
        });
        if enter {
            self.studio.confirm_selection();
        } else if escape {
            self.studio.cancel_selection();
        }
    }

    pub(crate) fn line_select_input(
        &mut self,
        target: LineLayer,
        events: &[PointerEvent],
        rect: egui::Rect,
        snap: bool,
    ) {
        for ev in events {
            let p = texel(self.screen_to_texel(ev.pos, rect));
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    // 押して前の選択を確定したときの知らせは残す
                    self.dismiss_status_overlay();
                    let grab = self
                        .studio
                        .selection()
                        .and_then(|sel| self.grab_at(sel, ev.pos, rect));
                    self.studio.press_selection(target, grab, p);
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    let texel_px =
                        rect.width() / self.studio.canvas_spec().width as f32 * self.view.zoom();
                    self.studio.release_selection(MIN_SELECT_PX / texel_px);
                    continue;
                }
            }
            self.studio.drag_selection(p, snap);
        }
        self.studio.preview_selection();
    }

    pub(crate) fn line_select_bar(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = self.studio.selection().filter(|s| !s.is_dragging()) else {
            return;
        };
        let (knob, _) = self.rotate_handle(sel, rect);
        let mut bounds = egui::Rect::from_min_max(knob, knob);
        for c in sel.corners() {
            bounds.extend_with(self.texel_to_screen(pos(c), rect));
        }
        let at = egui::pos2(bounds.center().x, bounds.bottom() + BAR_GAP_PX);
        let (mut commit, mut cancel) = (false, false);
        egui::Area::new(egui::Id::new("line_select_bar"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(at)
            .constrain_to(rect)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let button =
                            |label| egui::Button::new(label).min_size(egui::vec2(48.0, 32.0));
                        commit = ui.add(button("確定")).on_hover_text("Enter").clicked();
                        ui.add_space(8.0);
                        cancel = ui.add(button("取り消し")).on_hover_text("Esc").clicked();
                    });
                });
            });
        if commit {
            self.studio.confirm_selection();
        } else if cancel {
            self.studio.cancel_selection();
        }
    }

    pub(crate) fn line_select_cursor(&self, at: egui::Pos2, rect: egui::Rect) -> egui::CursorIcon {
        let Some(sel) = self.studio.selection().filter(|s| !s.is_dragging()) else {
            return egui::CursorIcon::Crosshair;
        };
        match self.grab_at(sel, at, rect) {
            Some(Grab::Corner(_)) if self.view.angle() != 0.0 || sel.angle() != 0.0 => {
                egui::CursorIcon::Grab
            }
            Some(Grab::Corner(k)) if k % 2 == 0 => egui::CursorIcon::ResizeNwSe,
            Some(Grab::Corner(_)) => egui::CursorIcon::ResizeNeSw,
            Some(Grab::Rotate) => egui::CursorIcon::Grab,
            Some(Grab::Inside) => egui::CursorIcon::Move,
            None => egui::CursorIcon::Crosshair,
        }
    }

    /// 明暗どちらの下地でも見えるよう黒と白で二重に引く
    pub(crate) fn draw_line_select(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = self.studio.selection() else {
            return;
        };
        let painter = ui.painter().with_clip_rect(rect);
        let corners = sel.corners().map(|c| self.texel_to_screen(pos(c), rect));
        for (width, color) in [
            (3.0, egui::Color32::from_black_alpha(140)),
            (1.0, egui::Color32::from_white_alpha(230)),
        ] {
            painter.add(egui::Shape::closed_line(
                corners.to_vec(),
                egui::Stroke::new(width, color),
            ));
        }
        if sel.is_drawing() {
            return;
        }
        let (knob, root) = self.rotate_handle(sel, rect);
        for (width, color) in [
            (3.0, egui::Color32::from_black_alpha(140)),
            (1.0, egui::Color32::from_white_alpha(230)),
        ] {
            painter.line_segment([root, knob], egui::Stroke::new(width, color));
        }
        painter.circle_filled(knob, ROTATE_RADIUS_PX, egui::Color32::WHITE);
        painter.circle_stroke(knob, ROTATE_RADIUS_PX, (1.0, egui::Color32::BLACK));
        for c in corners {
            let handle = egui::Rect::from_center_size(c, egui::Vec2::splat(HANDLE_HALF_PX * 2.0));
            painter.rect_filled(handle, egui::CornerRadius::ZERO, egui::Color32::WHITE);
            painter.rect_stroke(
                handle,
                egui::CornerRadius::ZERO,
                (1.0, egui::Color32::BLACK),
                egui::StrokeKind::Outside,
            );
        }
    }
}
