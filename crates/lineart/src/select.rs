//! 線画レイヤーの範囲選択と変形(拡大縮小・移動・回転)の状態。座標はすべてシミュのテクセル。
//! 動かしている間は、変形を始めたときの線画の複製から線画を作り直してプレビューにし、
//! 確定で履歴へ1件積む。

use crate::{LineLayer, LineTransform};
use geom::{Rect, Vec2, vec2};

/// Shift を押しながら回すときの刻み
pub const ROTATE_SNAP: f32 = std::f32::consts::PI / 12.0;
/// 縮小した範囲の短い辺の下限(シミュのテクセル)
pub const MIN_SIZE: f32 = 2.0;
/// 拡大の上限(倍)
pub const MAX_SCALE: f32 = 16.0;

/// 回す前の枠での隅の向き([`Selection::corners`] の並び = 左上から時計回り)
const CORNER_DIRS: [Vec2; 4] = [
    vec2(-1.0, -1.0),
    vec2(1.0, -1.0),
    vec2(1.0, 1.0),
    vec2(-1.0, 1.0),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// 範囲を引いている(起点)
    New(Vec2),
    /// 中身を動かしている(つかんだ点 − dst の中心)
    Move(Vec2),
    /// 隅をつかんで拡大縮小している。anchor = 動かない対角の隅、
    /// dir = 回す前の枠で anchor から見たつかんだ隅の向き(±1)
    Scale { anchor: Vec2, dir: Vec2 },
    /// 回転のハンドルをつかんで回している(回転角 − 中心から見たポインタの向き)
    Rotate(f32),
}

/// 既存の選択のどこをつかんだか
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grab {
    /// [`Selection::corners`] の添字
    Corner(usize),
    Rotate,
    Inside,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    layer: LineLayer,
    /// 選んだ範囲
    src: Rect,
    /// 中身の行き先(回す前の矩形)。src と同じで angle が 0 なら何も動かしていない
    dst: Rect,
    /// dst の中心まわりの回転(ラジアン。[`LineTransform::angle`] と同じ向き)
    angle: f32,
    /// 線画へ書いてあるプレビューの行き先と回転。None = まだ元の絵のまま(複製も取っていない)
    applied: Option<(Rect, f32)>,
    drag: Option<Drag>,
}

impl Selection {
    /// `at` から範囲を引き始める
    pub fn start(layer: LineLayer, at: Vec2) -> Self {
        let empty = Rect::from_min_max(at, at);
        Self {
            layer,
            src: empty,
            dst: empty,
            angle: 0.0,
            applied: None,
            drag: Some(Drag::New(at)),
        }
    }

    pub fn layer(&self) -> LineLayer {
        self.layer
    }

    pub fn src(&self) -> Rect {
        self.src
    }

    pub fn dst(&self) -> Rect {
        self.dst
    }

    pub fn angle(&self) -> f32 {
        self.angle
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 範囲を引いている最中(まだハンドルをつかめない)
    pub fn is_drawing(&self) -> bool {
        matches!(self.drag, Some(Drag::New(_)))
    }

    /// 確定すると履歴に載る変形があるか
    pub fn changed(&self) -> bool {
        self.dst != self.src || self.angle != 0.0
    }

    /// プレビューを線画へ書いたことがあるか(取り消しで元の絵へ戻す必要があるか)
    pub fn is_applied(&self) -> bool {
        self.applied.is_some()
    }

    pub fn transform(&self) -> LineTransform {
        LineTransform {
            src: self.src.to_array(),
            dst: self.dst.to_array(),
            angle: self.angle,
        }
    }

    /// 回した行き先の四隅(回す前の左上から時計回り)
    pub fn corners(&self) -> [Vec2; 4] {
        let center = self.dst.center();
        self.dst
            .corners_clockwise_from_min()
            .map(|c| center + (c - center).rotated(self.angle))
    }

    /// 回した行き先の上辺の中点(回転のハンドルの根元)
    pub fn top_mid(&self) -> Vec2 {
        let center = self.dst.center();
        center + (self.dst.center_top() - center).rotated(self.angle)
    }

    pub fn contains(&self, p: Vec2) -> bool {
        let center = self.dst.center();
        self.dst
            .contains(center + (p - center).rotated(-self.angle))
    }

    /// `grab` をポインタ位置 `p` でつかむ
    pub fn grab(&mut self, grab: Grab, p: Vec2) {
        self.drag = Some(match grab {
            Grab::Corner(k) => Drag::Scale {
                anchor: self.corners()[(k + 2) % 4],
                dir: CORNER_DIRS[k],
            },
            Grab::Rotate => Drag::Rotate(self.angle - (p - self.dst.center()).angle()),
            Grab::Inside => Drag::Move(p - self.dst.center()),
        });
    }

    /// つかんでいるものをポインタ位置 `p` へ動かす。範囲は `bounds`(キャンバス)の中に収める。
    /// `snap` で回転を [`ROTATE_SNAP`] 刻みにする
    pub fn drag_to(&mut self, p: Vec2, bounds: Rect, snap: bool) {
        match self.drag {
            Some(Drag::New(start)) => {
                self.src = Rect::from_two_pos(start, bounds.clamp(p));
                self.dst = self.src;
            }
            Some(Drag::Move(grab)) => {
                self.dst = Rect::from_center_size(p - grab, self.dst.size());
            }
            Some(Drag::Scale { anchor, dir }) => {
                self.dst = scaled_rect(self.src, anchor, dir, self.angle, p);
            }
            Some(Drag::Rotate(offset)) => {
                let mut angle = (p - self.dst.center()).angle() + offset;
                if snap {
                    angle = (angle / ROTATE_SNAP).round() * ROTATE_SNAP;
                }
                self.angle = wrap_angle(angle);
            }
            None => {}
        }
    }

    /// ポインタを離す。範囲を引いていた最中なら true(小さすぎる範囲を捨てるかは呼び出し側が画面の大きさで決める)
    pub fn release(&mut self) -> bool {
        matches!(self.drag.take(), Some(Drag::New(_)))
    }

    /// プレビューを書き直す必要があるなら、書く変形と、元の絵の複製をまだ取っていないか(初回)
    pub fn pending_preview(&self) -> Option<(LineTransform, bool)> {
        let moved = match self.applied {
            Some(applied) => applied != (self.dst, self.angle),
            None => self.changed(),
        };
        moved.then(|| (self.transform(), self.applied.is_none()))
    }

    /// [`Self::pending_preview`] の変形を線画へ書いた
    pub fn mark_applied(&mut self) {
        self.applied = Some((self.dst, self.angle));
    }
}

/// anchor を止めたまま、つかんだ隅を `p` へ寄せた行き先(回す前の矩形)。縦横比は src のまま保ち、
/// 2軸のうち大きく引いた方に倍率を合わせる。枠が `angle` だけ回っていても anchor は動かない
fn scaled_rect(src: Rect, anchor: Vec2, dir: Vec2, angle: f32, p: Vec2) -> Rect {
    let reach = (p - anchor).rotated(-angle) * dir;
    let size = src.size();
    let min_scale = MIN_SIZE / size.min_elem();
    let scale = (reach.x / size.x)
        .max(reach.y / size.y)
        .clamp(min_scale.min(1.0), MAX_SCALE);
    let size = size * scale;
    Rect::from_center_size(anchor + (dir * size * 0.5).rotated(angle), size)
}

/// 角度を (−π, π] に収める
fn wrap_angle(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = angle.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-3
    }

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(vec2(x0, y0), vec2(x1, y1))
    }

    #[test]
    fn scaled_rect_keeps_anchor_and_aspect() {
        let src = rect(10.0, 20.0, 50.0, 40.0);
        // 右下の隅を引く(左上が動かない)
        let (anchor, dir) = (src.min, vec2(1.0, 1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(90.0, 30.0));
        assert!(
            close(r.min, anchor) && close(r.max, vec2(90.0, 60.0)),
            "{r:?}"
        );
        // 左上の隅を引く(右下が動かない)
        let (anchor, dir) = (src.max, vec2(-1.0, -1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(30.0, 35.0));
        assert!(
            close(r.min, vec2(30.0, 30.0)) && close(r.max, anchor),
            "{r:?}"
        );
        // 対角の向こうまで寄せても裏返らず、短い辺が MIN_SIZE で止まる
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(80.0, 80.0));
        assert!(close(r.max, anchor), "{r:?}");
        assert!((r.height() - MIN_SIZE).abs() < 1e-3, "{r:?}");
        assert!((r.width() - MIN_SIZE * 2.0).abs() < 1e-3, "{r:?}");
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(-10000.0, 0.0));
        assert!((r.width() - src.width() * MAX_SCALE).abs() < 1e-2, "{r:?}");
    }

    #[test]
    fn scaled_rect_keeps_rotated_anchor() {
        let mut sel = Selection {
            layer: LineLayer::Pencil,
            src: rect(10.0, 20.0, 50.0, 40.0),
            dst: rect(10.0, 20.0, 50.0, 40.0),
            angle: std::f32::consts::FRAC_PI_2,
            applied: None,
            drag: None,
        };
        // 90° 回すと、回す前の左上は右上へ、右下は左下へ来る
        let corners = sel.corners();
        assert!(close(corners[0], vec2(40.0, 10.0)), "{corners:?}");
        assert!(close(corners[2], vec2(20.0, 50.0)), "{corners:?}");
        assert!(close(sel.top_mid(), vec2(40.0, 30.0)));
        assert!(sel.contains(vec2(25.0, 45.0)) && !sel.contains(vec2(45.0, 25.0)));

        // 回す前の右下の隅(いまは左下)を、対角から2倍の所まで引く
        let anchor = corners[0];
        let pull = anchor + (corners[2] - anchor) * 2.0;
        sel.grab(Grab::Corner(2), corners[2]);
        sel.drag_to(pull, rect(0.0, 0.0, 512.0, 512.0), false);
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

    #[test]
    fn preview_is_pending_until_applied() {
        let bounds = rect(0.0, 0.0, 512.0, 512.0);
        let mut sel = Selection::start(LineLayer::Pen, vec2(10.0, 10.0));
        sel.drag_to(vec2(50.0, 40.0), bounds, false);
        assert!(sel.release());
        assert_eq!(sel.src(), rect(10.0, 10.0, 50.0, 40.0));
        assert_eq!(sel.pending_preview(), None);

        sel.grab(Grab::Inside, vec2(30.0, 25.0));
        sel.drag_to(vec2(40.0, 25.0), bounds, false);
        let (t, first) = sel.pending_preview().unwrap();
        assert!(first);
        assert_eq!(t.dst, [20.0, 10.0, 60.0, 40.0]);
        sel.mark_applied();
        assert_eq!(sel.pending_preview(), None);
        assert!(!sel.release());

        sel.grab(Grab::Rotate, vec2(40.0, 0.0));
        sel.drag_to(vec2(70.0, 25.0), bounds, true);
        assert!((sel.angle() - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert_eq!(sel.pending_preview().map(|(_, first)| first), Some(false));
    }
}
