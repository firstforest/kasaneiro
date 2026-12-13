//! 線画レイヤーの範囲選択と変形(拡大縮小・移動・回転)。
//!
//! 矩形で囲んだ範囲の線を、四隅のハンドルで拡大縮小(縦横比固定)、内側のドラッグで移動、
//! 上辺の外の丸いハンドルで枠の中心まわりに回転する。
//! 動かしている間は、変形を始めたときの線画の複製(`GpuCanvas` の pen_base)から線画テクスチャを
//! 毎回作り直してプレビューにする。確定で線画の履歴へ1件積み、取り消しで複製へ戻す。

use crate::app::{PaintApp, UndoKind};
use crate::gpu::LineTarget;
use crate::input::{PointerEvent, PointerPhase};
use eframe::egui;
use paint_core::sim::LineTransform;
use paint_core::tool::{RasterTool, Tool};

/// 隅のハンドルをつかめる距離(画面 px)
const HANDLE_HIT: f32 = 12.0;
/// 隅のハンドルの四角の1辺の半分(画面 px)
const HANDLE_HALF: f32 = 4.0;
/// 回転のハンドルを上辺の中点から離す距離(画面 px)
const ROTATE_OFFSET: f32 = 24.0;
/// 回転のハンドルの丸の半径(画面 px)
const ROTATE_RADIUS: f32 = 5.0;
/// Shift を押しながら回すときの刻み
const ROTATE_SNAP: f32 = std::f32::consts::PI / 12.0;
/// 確定・取り消しのボタンを枠の下端から離す距離(画面 px)
const BAR_GAP: f32 = 12.0;
/// これより小さく囲んだ範囲は選択にしない(画面 px。クリックだけで選択が残らないように)
const MIN_SELECT_PX: f32 = 4.0;
/// 縮小した範囲の短い辺の下限(シミュのテクセル)
const MIN_SIZE: f32 = 2.0;
/// 拡大の上限(倍)
const MAX_SCALE: f32 = 16.0;

/// 選択中の範囲と、その中身の行き先
pub(in crate::app) struct LineSelect {
    target: LineTarget,
    /// 選んだ範囲(シミュのテクセル座標)
    src: egui::Rect,
    /// 中身の行き先(回す前の矩形)。src と同じで angle が 0 なら何も動かしていない
    dst: egui::Rect,
    /// dst の中心まわりの回転(ラジアン。[`LineTransform::angle`] と同じ向き)
    angle: f32,
    /// 線画テクスチャへ書いてあるプレビューの行き先と回転。None = まだ元の絵のまま(複製も取っていない)
    applied: Option<(egui::Rect, f32)>,
    drag: Option<Drag>,
}

enum Drag {
    /// 範囲を引いている(起点のテクセル)
    New(egui::Pos2),
    /// 中身を動かしている(つかんだ点 − dst の中心)
    Move(egui::Vec2),
    /// 隅をつかんで拡大縮小している。anchor = 動かない対角の隅、
    /// dir = 回す前の枠で anchor から見たつかんだ隅の向き(±1)
    Scale { anchor: egui::Pos2, dir: egui::Vec2 },
    /// 回転のハンドルをつかんで回している(回転角 − 中心から見たポインタの向き)
    Rotate(f32),
}

/// ベクトルを `angle` だけ回す([`LineTransform::angle`] と同じ向き)
fn rotate(v: egui::Vec2, angle: f32) -> egui::Vec2 {
    let (s, c) = angle.sin_cos();
    egui::vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

impl LineSelect {
    fn transform(&self) -> LineTransform {
        let flat = |r: egui::Rect| [r.min.x, r.min.y, r.max.x, r.max.y];
        LineTransform {
            src: flat(self.src),
            dst: flat(self.dst),
            angle: self.angle,
        }
    }

    /// 選んだ範囲を動かしてあるか
    fn changed(&self) -> bool {
        self.dst != self.src || self.angle != 0.0
    }

    /// 回した行き先の四隅(回す前の左上から時計回り)
    fn corners(&self) -> [egui::Pos2; 4] {
        let center = self.dst.center();
        [
            self.dst.left_top(),
            self.dst.right_top(),
            self.dst.right_bottom(),
            self.dst.left_bottom(),
        ]
        .map(|c| center + rotate(c - center, self.angle))
    }

    /// 回した行き先の上辺の中点(回転のハンドルの根元)
    fn top_mid(&self) -> egui::Pos2 {
        let center = self.dst.center();
        center + rotate(self.dst.center_top() - center, self.angle)
    }

    /// 点が回した行き先の中にあるか
    fn contains(&self, p: egui::Pos2) -> bool {
        let center = self.dst.center();
        self.dst.contains(center + rotate(p - center, -self.angle))
    }
}

/// anchor を止めたまま、つかんだ隅を `p` へ寄せた行き先(回す前の矩形)。縦横比は src のまま保ち、
/// 2軸のうち大きく引いた方に倍率を合わせる。枠が `angle` だけ回っていても anchor は動かない
fn scaled_rect(
    src: egui::Rect,
    anchor: egui::Pos2,
    dir: egui::Vec2,
    angle: f32,
    p: egui::Pos2,
) -> egui::Rect {
    let reach = rotate(p - anchor, -angle) * dir;
    let size = src.size();
    let min_scale = MIN_SIZE / size.min_elem();
    let scale = (reach.x / size.x)
        .max(reach.y / size.y)
        .clamp(min_scale.min(1.0), MAX_SCALE);
    let size = size * scale;
    egui::Rect::from_center_size(anchor + rotate(dir * size * 0.5, angle), size)
}

/// 中心から見た点の向き(ラジアン)
fn direction(center: egui::Pos2, p: egui::Pos2) -> f32 {
    let d = p - center;
    d.y.atan2(d.x)
}

/// 角度を (−π, π] に収める
fn wrap_angle(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = angle.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

impl PaintApp {
    /// 範囲選択ツールが選ばれているときの対象の線画
    pub(in crate::app) fn select_target(&self) -> Option<LineTarget> {
        match self.tool {
            Tool::Select { kind } => Some(match kind {
                RasterTool::Pencil => LineTarget::Pencil,
                RasterTool::Pen => LineTarget::Pen,
                RasterTool::Highlight => LineTarget::Highlight,
            }),
            _ => None,
        }
    }

    /// 範囲が選ばれているか(確定・取り消しができるか)
    fn has_line_select(&self) -> bool {
        self.line_select.as_ref().is_some_and(|s| s.drag.is_none())
    }

    /// 選んだ範囲を動かしてあるか(確定すると履歴に載る変形があるか)
    pub(in crate::app) fn line_select_changed(&self) -> bool {
        self.line_select.as_ref().is_some_and(LineSelect::changed)
    }

    /// 選択の対象でないツール・レイヤーへ移っていたら、動かした分を確定して選択を外す
    pub(in crate::app) fn sync_line_select(&mut self) {
        if let Some(sel) = &self.line_select
            && self.select_target() != Some(sel.target)
        {
            self.commit_line_select();
        }
    }

    /// 選択を外す。動かしてあれば線画の履歴へ1件積む(線画テクスチャはプレビューのまま確定)
    pub(in crate::app) fn commit_line_select(&mut self) {
        let Some(sel) = self.line_select.take() else {
            return;
        };
        if sel.applied.is_some() && sel.changed() {
            self.line_history
                .push_transform(sel.target, sel.transform());
            self.undo_stack.push(UndoKind::Line);
            self.status_msg = Some("選んだ範囲を変形しました".to_owned());
        }
    }

    /// 選択を外し、動かした分を元の絵へ戻す。絵を戻したら true
    pub(in crate::app) fn cancel_line_select(&mut self) -> bool {
        let Some(sel) = self.line_select.take() else {
            return false;
        };
        if sel.applied.is_none() {
            return false;
        }
        let target = sel.target;
        self.run_canvas_action(move |c, d, q| {
            c.restore_line_base(d, q, target);
            Ok(())
        });
        sel.changed()
    }

    /// 回転のハンドルの画面上の位置(上辺の中点から、枠の外へ ROTATE_OFFSET だけ離した所)と、その根元
    fn rotate_handle(&self, sel: &LineSelect, rect: egui::Rect) -> (egui::Pos2, egui::Pos2) {
        let root = self.texel_to_screen(sel.top_mid(), rect);
        let center = self.texel_to_screen(sel.dst.center(), rect);
        let out = (root - center).normalized();
        // 枠が潰れて向きが決まらないときは画面の上へ出す
        let out = if out.is_finite() {
            out
        } else {
            egui::vec2(0.0, -1.0)
        };
        (root + out * ROTATE_OFFSET, root)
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
        target: LineTarget,
        events: &[PointerEvent],
        rect: egui::Rect,
        snap: bool,
    ) {
        let bounds = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(self.canvas.width as f32, self.canvas.height as f32),
        );
        for ev in events {
            let p = self.screen_to_texel(ev.pos, rect).to_pos2();
            match ev.phase {
                PointerPhase::Down => {
                    if !rect.contains(ev.pos) {
                        continue;
                    }
                    let grab = self.line_select.as_ref().and_then(|sel| {
                        let corners = sel.corners();
                        let hit = (0..4).find(|&k| {
                            self.texel_to_screen(corners[k], rect).distance(ev.pos) <= HANDLE_HIT
                        });
                        // 回す前の枠での隅の向き(corners の並び = 左上から時計回り)
                        const DIRS: [egui::Vec2; 4] = [
                            egui::vec2(-1.0, -1.0),
                            egui::vec2(1.0, -1.0),
                            egui::vec2(1.0, 1.0),
                            egui::vec2(-1.0, 1.0),
                        ];
                        let (knob, _) = self.rotate_handle(sel, rect);
                        match hit {
                            Some(k) => Some(Drag::Scale {
                                anchor: corners[(k + 2) % 4],
                                dir: DIRS[k],
                            }),
                            None if knob.distance(ev.pos) <= HANDLE_HIT => {
                                Some(Drag::Rotate(sel.angle - direction(sel.dst.center(), p)))
                            }
                            None if sel.contains(p) => Some(Drag::Move(p - sel.dst.center())),
                            None => None,
                        }
                    });
                    match grab {
                        Some(drag) => {
                            if let Some(sel) = &mut self.line_select {
                                sel.drag = Some(drag);
                            }
                        }
                        None => {
                            self.commit_line_select();
                            let start = bounds.clamp(p);
                            let empty = egui::Rect::from_min_max(start, start);
                            self.line_select = Some(LineSelect {
                                target,
                                src: empty,
                                dst: empty,
                                angle: 0.0,
                                applied: None,
                                drag: Some(Drag::New(start)),
                            });
                        }
                    }
                }
                PointerPhase::Move => {}
                PointerPhase::Up => {
                    let texel_px = rect.width() / self.canvas.width as f32 * self.view_zoom;
                    let keep = self.line_select.as_mut().is_some_and(|sel| {
                        let drawn = matches!(sel.drag.take(), Some(Drag::New(_)));
                        !drawn || (sel.src.size() * texel_px).min_elem() >= MIN_SELECT_PX
                    });
                    if !keep {
                        self.line_select = None;
                    }
                    continue;
                }
            }
            let Some(sel) = &mut self.line_select else {
                continue;
            };
            match sel.drag {
                Some(Drag::New(start)) => {
                    sel.src = egui::Rect::from_two_pos(start, bounds.clamp(p));
                    sel.dst = sel.src;
                }
                Some(Drag::Move(grab)) => {
                    sel.dst = egui::Rect::from_center_size(p - grab, sel.dst.size());
                }
                Some(Drag::Scale { anchor, dir }) => {
                    sel.dst = scaled_rect(sel.src, anchor, dir, sel.angle, p);
                }
                Some(Drag::Rotate(offset)) => {
                    let mut angle = direction(sel.dst.center(), p) + offset;
                    if snap {
                        angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
                    }
                    sel.angle = wrap_angle(angle);
                }
                None => {}
            }
        }
        self.preview_line_select();
    }

    /// 行き先が変わっていたら、元の絵から線画テクスチャを作り直す。最初の1回の前に元の絵を複製する
    fn preview_line_select(&mut self) {
        let Some(sel) = &self.line_select else {
            return;
        };
        let pose = (sel.dst, sel.angle);
        let moved = match sel.applied {
            Some(applied) => applied != pose,
            None => sel.changed(),
        };
        if !moved {
            return;
        }
        let (target, transform, first) = (sel.target, sel.transform(), sel.applied.is_none());
        let ok = self.run_canvas_action(move |c, d, q| {
            if first {
                c.snapshot_line_base(d, q, target);
            }
            c.apply_line_transform(d, q, target, &transform)
        });
        if ok && let Some(sel) = &mut self.line_select {
            sel.applied = Some(pose);
        }
    }

    /// 確定・取り消しのボタンを、選択の枠のすぐ下に浮かせて出す(キーボードなしでも終えられるように)。
    /// 枠と回転のハンドルに重ならない位置に置き、キャンバスの枠からはみ出す分は内側へ寄せる。
    /// ドラッグ中は邪魔にならないよう出さない
    pub(in crate::app) fn line_select_bar(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = self.line_select.as_ref().filter(|s| s.drag.is_none()) else {
            return;
        };
        let (knob, _) = self.rotate_handle(sel, rect);
        let mut bounds = egui::Rect::from_min_max(knob, knob);
        for c in sel.corners() {
            bounds.extend_with(self.texel_to_screen(c, rect));
        }
        let pos = egui::pos2(bounds.center().x, bounds.bottom() + BAR_GAP);
        let (mut commit, mut cancel) = (false, false);
        egui::Area::new(egui::Id::new("line_select_bar"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(pos)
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
        pos: egui::Pos2,
        rect: egui::Rect,
    ) -> egui::CursorIcon {
        let Some(sel) = self.line_select.as_ref().filter(|s| s.drag.is_none()) else {
            return egui::CursorIcon::Crosshair;
        };
        let corners = sel.corners();
        let hit =
            (0..4).find(|&k| self.texel_to_screen(corners[k], rect).distance(pos) <= HANDLE_HIT);
        let (knob, _) = self.rotate_handle(sel, rect);
        match hit {
            Some(_) if self.view_angle != 0.0 || sel.angle != 0.0 => egui::CursorIcon::Grab,
            Some(k) if k % 2 == 0 => egui::CursorIcon::ResizeNwSe,
            Some(_) => egui::CursorIcon::ResizeNeSw,
            None if knob.distance(pos) <= HANDLE_HIT => egui::CursorIcon::Grab,
            None if sel.contains(self.screen_to_texel(pos, rect).to_pos2()) => {
                egui::CursorIcon::Move
            }
            None => egui::CursorIcon::Crosshair,
        }
    }

    /// 選択の枠と隅のハンドルをキャンバスに重ねる。明暗どちらの下地でも見えるよう黒と白で二重に引く
    pub(in crate::app) fn draw_line_select(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(sel) = &self.line_select else {
            return;
        };
        let painter = ui.painter().with_clip_rect(rect);
        let corners = sel.corners().map(|c| self.texel_to_screen(c, rect));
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
        if sel.drag.as_ref().is_some_and(|d| matches!(d, Drag::New(_))) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: egui::Pos2, b: egui::Pos2) -> bool {
        a.distance(b) < 1e-3
    }

    /// 隅を引くと対角の隅は動かず、縦横比を保ったまま大きく引いた軸に倍率が合う。
    /// 引きすぎ・寄せすぎは上限・下限で止まる
    #[test]
    fn scaled_rect_keeps_anchor_and_aspect() {
        let src = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(50.0, 40.0));
        // 右下の隅を引く(左上が動かない)
        let (anchor, dir) = (src.left_top(), egui::vec2(1.0, 1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, egui::pos2(90.0, 30.0));
        assert!(
            close(r.min, anchor) && close(r.max, egui::pos2(90.0, 60.0)),
            "{r:?}"
        );
        // 左上の隅を引く(右下が動かない)
        let (anchor, dir) = (src.right_bottom(), egui::vec2(-1.0, -1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, egui::pos2(30.0, 35.0));
        assert!(
            close(r.min, egui::pos2(30.0, 30.0)) && close(r.max, anchor),
            "{r:?}"
        );
        // 対角の向こうまで寄せても裏返らず、短い辺が MIN_SIZE で止まる
        let r = scaled_rect(src, anchor, dir, 0.0, egui::pos2(80.0, 80.0));
        assert!(close(r.max, anchor), "{r:?}");
        assert!((r.height() - MIN_SIZE).abs() < 1e-3, "{r:?}");
        assert!((r.width() - MIN_SIZE * 2.0).abs() < 1e-3, "{r:?}");
        let r = scaled_rect(src, anchor, dir, 0.0, egui::pos2(-10000.0, 0.0));
        assert!((r.width() - src.width() * MAX_SCALE).abs() < 1e-2, "{r:?}");
    }

    /// 回した枠でも、隅を引くと対角の隅(回した位置)は動かず、つかんだ隅がポインタへ来る
    #[test]
    fn scaled_rect_keeps_rotated_anchor() {
        let mut sel = LineSelect {
            target: LineTarget::Pencil,
            src: egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(50.0, 40.0)),
            dst: egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(50.0, 40.0)),
            angle: std::f32::consts::FRAC_PI_2,
            applied: None,
            drag: None,
        };
        // 90° 回すと、回す前の左上は右上へ、右下は左下へ来る
        let corners = sel.corners();
        assert!(close(corners[0], egui::pos2(40.0, 10.0)), "{corners:?}");
        assert!(close(corners[2], egui::pos2(20.0, 50.0)), "{corners:?}");
        assert!(close(sel.top_mid(), egui::pos2(40.0, 30.0)));
        assert!(sel.contains(egui::pos2(25.0, 45.0)) && !sel.contains(egui::pos2(45.0, 25.0)));

        // 回す前の右下の隅(いまは左下)を、対角から2倍の所まで引く
        let anchor = corners[0];
        let pull = anchor + (corners[2] - anchor) * 2.0;
        sel.dst = scaled_rect(sel.src, anchor, egui::vec2(1.0, 1.0), sel.angle, pull);
        assert!((sel.dst.width() - 80.0).abs() < 1e-3, "{:?}", sel.dst);
        let corners = sel.corners();
        assert!(close(corners[0], anchor), "{corners:?}");
        assert!(close(corners[2], pull), "{corners:?}");
    }

    #[test]
    fn wrap_angle_stays_in_half_turn() {
        use std::f32::consts::PI;
        assert!((wrap_angle(1.5 * PI) + 0.5 * PI).abs() < 1e-5);
        assert!((wrap_angle(-1.5 * PI) - 0.5 * PI).abs() < 1e-5);
        assert_eq!(wrap_angle(0.0), 0.0);
    }
}
