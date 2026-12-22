//! 平面の点・ベクトルと軸に沿った矩形。キャンバスのテクセル座標と画面の座標の両方で使う。

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Vec2 {
    pub const ZERO: Self = vec2(0.0, 0.0);

    pub fn splat(v: f32) -> Self {
        vec2(v, v)
    }

    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }

    pub fn min_elem(self) -> f32 {
        self.x.min(self.y)
    }

    pub fn max(self, other: Self) -> Self {
        vec2(self.x.max(other.x), self.y.max(other.y))
    }

    pub fn min(self, other: Self) -> Self {
        vec2(self.x.min(other.x), self.y.min(other.y))
    }

    pub fn clamp(self, lo: Self, hi: Self) -> Self {
        self.max(lo).min(hi)
    }

    /// 長さ 1 にしたもの。長さ 0 なら成分が NaN になる
    pub fn normalized(self) -> Self {
        self / self.length()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// `angle` だけ回す。点 (x, y) を (x·cos − y·sin, x·sin + y·cos) へ写す向き
    /// (y が下向きの座標なので、画面では正が時計回り)
    pub fn rotated(self, angle: f32) -> Self {
        let (s, c) = angle.sin_cos();
        vec2(self.x * c - self.y * s, self.x * s + self.y * c)
    }

    /// x 軸から見た向き(ラジアン)
    pub fn angle(self) -> f32 {
        self.y.atan2(self.x)
    }

    pub fn to_array(self) -> [f32; 2] {
        [self.x, self.y]
    }
}

impl From<[f32; 2]> for Vec2 {
    fn from([x, y]: [f32; 2]) -> Self {
        vec2(x, y)
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        vec2(self.x + o.x, self.y + o.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        vec2(self.x - o.x, self.y - o.y)
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        vec2(-self.x, -self.y)
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        vec2(self.x * k, self.y * k)
    }
}

/// 成分ごとの積
impl Mul for Vec2 {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        vec2(self.x * o.x, self.y * o.y)
    }
}

impl Div<f32> for Vec2 {
    type Output = Self;
    fn div(self, k: f32) -> Self {
        vec2(self.x / k, self.y / k)
    }
}

/// 成分ごとの商
impl Div for Vec2 {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        vec2(self.x / o.x, self.y / o.y)
    }
}

/// 軸に沿った矩形。`min` が左上(y は下向き)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn from_min_max(min: Vec2, max: Vec2) -> Self {
        Self { min, max }
    }

    pub fn from_min_size(min: Vec2, size: Vec2) -> Self {
        Self::from_min_max(min, min + size)
    }

    /// 2点を対角に持つ矩形(どちらが左上でもよい)
    pub fn from_two_pos(a: Vec2, b: Vec2) -> Self {
        Self::from_min_max(a.min(b), a.max(b))
    }

    pub fn from_center_size(center: Vec2, size: Vec2) -> Self {
        Self::from_min_max(center - size * 0.5, center + size * 0.5)
    }

    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }

    pub fn center_top(&self) -> Vec2 {
        vec2(self.center().x, self.min.y)
    }

    /// 左上から時計回り
    pub fn corners(&self) -> [Vec2; 4] {
        [
            self.min,
            vec2(self.max.x, self.min.y),
            self.max,
            vec2(self.min.x, self.max.y),
        ]
    }

    pub fn contains(&self, p: Vec2) -> bool {
        self.min.x <= p.x && p.x <= self.max.x && self.min.y <= p.y && p.y <= self.max.y
    }

    /// `p` を矩形の中へ寄せた点
    pub fn clamp(&self, p: Vec2) -> Vec2 {
        p.clamp(self.min, self.max)
    }

    /// [min_x, min_y, max_x, max_y]
    pub fn to_array(&self) -> [f32; 4] {
        [self.min.x, self.min.y, self.max.x, self.max.y]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_is_clockwise_on_screen() {
        let v = vec2(1.0, 0.0).rotated(std::f32::consts::FRAC_PI_2);
        assert!(v.distance(vec2(0.0, 1.0)) < 1e-6);
        assert!((vec2(0.0, 1.0).angle() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn rect_from_two_pos_orders_corners() {
        let r = Rect::from_two_pos(vec2(5.0, 1.0), vec2(1.0, 4.0));
        assert_eq!(r.min, vec2(1.0, 1.0));
        assert_eq!(r.max, vec2(5.0, 4.0));
        assert_eq!(r.corners()[1], vec2(5.0, 1.0));
        assert_eq!(r.clamp(vec2(9.0, 0.0)), vec2(5.0, 1.0));
    }
}
