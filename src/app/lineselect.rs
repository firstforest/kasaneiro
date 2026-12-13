//! 線画の範囲選択([`lineart::Selection`])のポインタ入力・カーソル・枠とボタンの描画。
//! 動かしている間のプレビューは `GpuCanvas` の pen_base に取った元の絵から作り直す。

use crate::app::{PaintApp, UndoKind};
use crate::input::{PointerEvent, PointerPhase};
use ::tool::Tool;
use eframe::egui;
use geom::Rect;
use lineart::LineLayer;
use lineart::select::{Grab, Selection};

/// 隅のハンドルをつかめる距離(画面 px)
const HANDLE_HIT: f32 = 12.0;
/// 隅のハンドルの四角の1辺の半分(画面 px)
const HANDLE_HALF: f32 = 4.0;
/// 回転のハンドルを上辺の中点から離す距離(画面 px)
const ROTATE_OFFSET: f32 = 24.0;
/// 回転のハンドルの丸の半径(画面 px)
const ROTATE_RADIUS: f32 = 5.0;
/// 確定・取り消しのボタンを枠の下端から離す距離(画面 px)
const BAR_GAP: f32 = 12.0;
/// これより小さく囲んだ範囲は選択にしない(画面 px。クリックだけで選択が残らないように)
const MIN_SELECT_PX: f32 = 4.0;

fn pos(v: geom::Vec2) -> egui::Pos2 {
    egui::pos2(v.x, v.y)
}

fn texel(v: egui::Vec2) -> geom::Vec2 {
    geom::vec2(v.x, v.y)
}

impl PaintApp {
    pub(in crate::app) fn select_target(&self) -> Option<LineLayer> {
        match self.tool {
            Tool::Select { kind } => Some(kind),
            _ => None,
        }
    }

    fn has_line_select(&self) -> bool {
        self.line_select.as_ref().is_some_and(|s| !s.is_dragging())
    }

    /// 確定すると履歴に載る変形があるか
    pub(in crate::app) fn line_select_changed(&self) -> bool {
        self.line_select.as_ref().is_some_and(Selection::changed)
    }

    /// 選択の対象でないツール・レイヤーへ移っていたら、動かした分を確定して選択を外す
    pub(in crate::app) fn sync_line_select(&mut self) {
        if let Some(sel) = &self.line_select
            && self.select_target() != Some(sel.layer())
        {
            self.commit_line_select();
        }
    }

    /// 選択を外す。動かしてあれば線画の履歴へ1件積む(線画テクスチャはプレビューのまま確定)
    pub(in crate::app) fn commit_line_select(&mut self) {
        let Some(sel) = self.line_select.take() else {
            return;
        };
        if sel.is_applied() && sel.changed() {
            self.line_history
                .push_transform(sel.layer(), sel.transform());
            self.undo_stack.push(UndoKind::Line);
            self.status_msg = Some("選んだ範囲を変形しました".to_owned());
        }
    }

    /// 選択を外し、動かした分を元の絵へ戻す。絵を戻したら true
    pub(in crate::app) fn cancel_line_select(&mut self) -> bool {
        let Some(sel) = self.line_select.take() else {
            return false;
        };
        if !sel.is_applied() {
            return false;
        }
        let target = sel.layer();
        self.run_canvas_action(move |c, d, q| {
            c.restore_line_base(d, q, target);
            Ok(())
        });
        sel.changed()
    }

    /// 回転のハンドルの画面上の位置(上辺の中点から、枠の外へ ROTATE_OFFSET だけ離した所)と、その根元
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
        (root + out * ROTATE_OFFSET, root)
    }

    /// 画面上の `at` が選択のどこに当たるか
    fn grab_at(&self, sel: &Selection, at: egui::Pos2, rect: egui::Rect) -> Option<Grab> {
        let corners = sel.corners();
        if let Some(k) =
            (0..4).find(|&k| self.texel_to_screen(pos(corners[k]), rect).distance(at) <= HANDLE_HIT)
        {
            return Some(Grab::Corner(k));
        }
        let (knob, _) = self.rotate_handle(sel, rect);
        if knob.distance(at) <= HANDLE_HIT {
            return Some(Grab::Rotate);
        }
        sel.contains(texel(self.screen_to_texel(at, rect)))
            .then_some(Grab::Inside)
    }

    /// 選択を、絵に触れずに捨てる(キャンバスごと作り直す・読み込むとき)
    pub(in crate::app) fn drop_line_select(&mut self) {
        self.line_select = None;
    }

    /// Enter = 確定 / Esc = 取り消し(テキスト入力中は奪わない)
    pub(in crate::app) fn line_select_keys(&mut self, ctx: &egui::Context) {
        if !self.has_line_select() || ctx.egui_wants_keyboard_input() {
            return;
        }
        let (enter, escape) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if enter {
            self.commit_line_select();
        } else if escape {
            self.cancel_line_select();
        }
    }

    /// 範囲選択ツールのポインタ入力: 何もない所のドラッグ = 範囲を引く、隅のドラッグ = 拡大縮小、
    /// 丸いハンドルのドラッグ = 回転(`snap` で 15° 刻み)、内側のドラッグ = 移動、
    /// 選択の外を押す = 確定して引き直す
    pub(in crate::app) fn line_select_input(
        &mut self,
        target: LineLayer,
        events: &[PointerEvent],
        rect: egui::Rect,
        snap: bool,
    ) {
        let bounds = Rect::from_min_size(
            geom::Vec2::ZERO,
            geom::vec2(self.canvas.width as f32, self.canvas.height as f32),
        );
        for ev in events {
            let p = texel(self.screen_to_texel(ev.pos, rect));
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    let grab = self
                        .line_select
                        .as_ref()
                        .and_then(|sel| self.grab_at(sel, ev.pos, rect));
                    match (grab, &mut self.line_select) {
                        (Some(grab), Some(sel)) => sel.grab(grab, p),
                        _ => {
                            self.commit_line_select();
                            self.line_select = Some(Selection::start(target, bounds.clamp(p)));
                        }
                    }
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    let texel_px = rect.width() / self.canvas.width as f32 * self.view.zoom();
                    let keep = self.line_select.as_mut().is_some_and(|sel| {
                        !sel.release() || (sel.src().size() * texel_px).min_elem() >= MIN_SELECT_PX
                    });
                    if !keep {
                        self.line_select = None;
                    }
                    continue;
                }
            }
            if let Some(sel) = &mut self.line_select {
                sel.drag_to(p, bounds, snap);
            }
        }
        self.preview_line_select();
    }

    /// 行き先が変わっていたら、元の絵から線画テクスチャを作り直す。最初の1回の前に元の絵を複製する
    fn preview_line_select(&mut self) {
        let Some(sel) = &self.line_select else {
            return;
        };
        let Some((transform, first)) = sel.pending_preview() else {
            return;
        };
        let target = sel.layer();
        let ok = self.run_canvas_action(move |c, d, q| {
            if first {
                c.snapshot_line_base(d, q, target);
            }
            c.apply_line_transform(d, q, target, &transform)
        });
        if ok && let Some(sel) = &mut self.line_select {
            sel.mark_applied();
        }
    }

    /// 確定・取り消しのボタンを、選択の枠のすぐ下に浮かせて出す(キーボードなしでも終えられるように)。
    /// 枠と回転のハンドルに重ならない位置に置き、キャンバスの枠からはみ出す分は内側へ寄せる。
    /// ドラッグ中は邪魔にならないよう出さない
    pub(in crate::app) fn line_select_bar(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = self.line_select.as_ref().filter(|s| !s.is_dragging()) else {
            return;
        };
        let (knob, _) = self.rotate_handle(sel, rect);
        let mut bounds = egui::Rect::from_min_max(knob, knob);
        for c in sel.corners() {
            bounds.extend_with(self.texel_to_screen(pos(c), rect));
        }
        let at = egui::pos2(bounds.center().x, bounds.bottom() + BAR_GAP);
        let (mut commit, mut cancel) = (false, false);
        egui::Area::new(egui::Id::new("line_select_bar"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(at)
            .constrain_to(rect)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        commit = ui
                            .button("確定")
                            .on_hover_text("変形を確定する(Enter)")
                            .clicked();
                        cancel = ui
                            .button("取り消し")
                            .on_hover_text("動かす前に戻して選択を外す(Esc)")
                            .clicked();
                    });
                });
            });
        if commit {
            self.commit_line_select();
        } else if cancel {
            self.cancel_line_select();
        }
    }

    /// 範囲選択ツールのカーソル: 隅の上 = 拡大縮小、丸いハンドルの上 = 回転、選択の内側 = 移動、
    /// それ以外 = 範囲を引く十字。拡大縮小の矢印の向きは、表示も枠も回していないときだけ隅の向きに合わせる
    pub(in crate::app) fn line_select_cursor(
        &self,
        at: egui::Pos2,
        rect: egui::Rect,
    ) -> egui::CursorIcon {
        let Some(sel) = self.line_select.as_ref().filter(|s| !s.is_dragging()) else {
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

    /// 選択の枠と隅のハンドルをキャンバスに重ねる。明暗どちらの下地でも見えるよう黒と白で二重に引く
    pub(in crate::app) fn draw_line_select(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = &self.line_select else {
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
        // 範囲を引いている間はハンドルを出さない(まだつかめない)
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
        painter.circle_filled(knob, ROTATE_RADIUS, egui::Color32::WHITE);
        painter.circle_stroke(knob, ROTATE_RADIUS, (1.0, egui::Color32::BLACK));
        for c in corners {
            let handle = egui::Rect::from_center_size(c, egui::Vec2::splat(HANDLE_HALF * 2.0));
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
