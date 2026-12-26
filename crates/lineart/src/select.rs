//! 座標はすべてシミュのテクセル

use crate::{LineLayer, LineTransform};
use geom::{Rect, Vec2, vec2};

pub const ROTATE_SNAP_RADIANS: f32 = std::f32::consts::PI / 12.0;
pub const MIN_SIZE_TEXELS: f32 = 2.0;
pub const MAX_SCALE: f32 = 16.0;

/// [`Selection::corners`] の並び = 左上から時計回り
const CORNER_DIRS: [Vec2; 4] = [
    vec2(-1.0, -1.0),
    vec2(1.0, -1.0),
    vec2(1.0, 1.0),
    vec2(-1.0, 1.0),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    New(Vec2),
    /// つかんだ点 − dst の中心
    Move(Vec2),
    /// anchor = 動かない対角の隅、dir = 回す前の枠で anchor から見たつかんだ隅の向き(±1)
    Scale {
        anchor: Vec2,
        dir: Vec2,
    },
    /// 回転角 − 中心から見たポインタの向き
    Rotate(f32),
}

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
    src: Rect,
    /// 回す前の矩形
    dst: Rect,
    angle: f32,
    /// None = まだ元の絵のまま(複製も取っていない)
    applied: Option<(Rect, f32)>,
    drag: Option<Drag>,
}

impl Selection {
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

    pub fn is_drawing(&self) -> bool {
        matches!(self.drag, Some(Drag::New(_)))
    }

    pub fn changed(&self) -> bool {
        self.dst != self.src || self.angle != 0.0
    }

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

    /// 回す前の左上から時計回り
    pub fn corners(&self) -> [Vec2; 4] {
        let center = self.dst.center();
        self.dst
            .corners_clockwise_from_min()
            .map(|c| center + (c - center).rotated(self.angle))
    }

    pub fn top_mid(&self) -> Vec2 {
        let center = self.dst.center();
        center + (self.dst.center_top() - center).rotated(self.angle)
    }

    pub fn contains(&self, p: Vec2) -> bool {
        let center = self.dst.center();
        self.dst
            .contains(center + (p - center).rotated(-self.angle))
    }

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
                    angle = (angle / ROTATE_SNAP_RADIANS).round() * ROTATE_SNAP_RADIANS;
                }
                self.angle = wrap_angle(angle);
            }
            None => {}
        }
    }

    /// 範囲を引いていた最中なら true(小さすぎる範囲を捨てるかは呼び出し側が画面の大きさで決める)
    pub fn release(&mut self) -> bool {
        matches!(self.drag.take(), Some(Drag::New(_)))
    }

    /// bool = 元の絵の複製をまだ取っていないか
    pub fn pending_preview(&self) -> Option<(LineTransform, bool)> {
        let moved = match self.applied {
            Some(applied) => applied != (self.dst, self.angle),
            None => self.changed(),
        };
        moved.then(|| (self.transform(), self.applied.is_none()))
    }

    pub fn mark_applied(&mut self) {
        self.applied = Some((self.dst, self.angle));
    }
}

/// 縦横比は src のまま保ち、2軸のうち大きく引いた方に倍率を合わせる
fn scaled_rect(src: Rect, anchor: Vec2, dir: Vec2, angle: f32, p: Vec2) -> Rect {
    let reach = (p - anchor).rotated(-angle) * dir;
    let size = src.size();
    let min_scale = MIN_SIZE_TEXELS / size.min_elem();
    let scale = (reach.x / size.x)
        .max(reach.y / size.y)
        .clamp(min_scale.min(1.0), MAX_SCALE);
    let size = size * scale;
    Rect::from_center_size(anchor + (dir * size * 0.5).rotated(angle), size)
}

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
        let (anchor, dir) = (src.min, vec2(1.0, 1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(90.0, 30.0));
        assert!(
            close(r.min, anchor) && close(r.max, vec2(90.0, 60.0)),
            "{r:?}"
        );
        let (anchor, dir) = (src.max, vec2(-1.0, -1.0));
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(30.0, 35.0));
        assert!(
            close(r.min, vec2(30.0, 30.0)) && close(r.max, anchor),
            "{r:?}"
        );
        let r = scaled_rect(src, anchor, dir, 0.0, vec2(80.0, 80.0));
        assert!(close(r.max, anchor), "{r:?}");
        assert!((r.height() - MIN_SIZE_TEXELS).abs() < 1e-3, "{r:?}");
        assert!((r.width() - MIN_SIZE_TEXELS * 2.0).abs() < 1e-3, "{r:?}");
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
        let corners = sel.corners();
        assert!(close(corners[0], vec2(40.0, 10.0)), "{corners:?}");
        assert!(close(corners[2], vec2(20.0, 50.0)), "{corners:?}");
        assert!(close(sel.top_mid(), vec2(40.0, 30.0)));
        assert!(sel.contains(vec2(25.0, 45.0)) && !sel.contains(vec2(45.0, 25.0)));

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
