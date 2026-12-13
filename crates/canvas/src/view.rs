//! キャンバスの見え方(拡大・パン・回転)と、画面 uv ⇄ キャンバスの写像。
//! 画面 uv はキャンバス枠の左上 0・右下 1。枠はキャンバスと同じ縦横比で置く。

use crate::CanvasSpec;
use geom::{Vec2, vec2};

/// テクセルが潰れない範囲の実用上限
pub const MAX_ZOOM: f32 = 32.0;
/// ボタンと Shift+ホイールで回す刻み
pub const ROTATE_STEP: f32 = std::f32::consts::PI / 12.0;

/// 写像は canvas_uv = center + S⁻¹·R(θ)·S·(画面uv − 0.5)·span(span = 1/zoom、S = diag(横÷縦, 1))。
/// display.wgsl の fs_main と同じ式
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// 1 = キャンバス全体が枠に収まる。[1, MAX_ZOOM]
    zoom: f32,
    /// 画面中心に来るキャンバス uv。回転なしなら窓をキャンバス内に収め、回転時は中心だけ [0,1] に留める
    center: Vec2,
    /// 画面中心まわりの回転(ラジアン、[−π, π])
    angle: f32,
    /// キャンバスの大きさ(テクセル)
    size: Vec2,
}

impl View {
    /// 全体表示・無回転
    pub fn new(spec: &CanvasSpec) -> Self {
        Self {
            zoom: 1.0,
            center: vec2(0.5, 0.5),
            angle: 0.0,
            size: vec2(spec.width as f32, spec.height as f32),
        }
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn center(&self) -> Vec2 {
        self.center
    }

    pub fn angle(&self) -> f32 {
        self.angle
    }

    /// 横 ÷ 縦
    pub fn aspect(&self) -> f32 {
        self.size.x / self.size.y
    }

    /// 全体表示・無回転から動いているか
    pub fn is_moved(&self) -> bool {
        self.zoom > 1.0 || self.angle != 0.0
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.center = vec2(0.5, 0.5);
        self.angle = 0.0;
    }

    /// [−π, π] の外なら折り返す
    pub fn set_angle(&mut self, angle: f32) {
        use std::f32::consts::PI;
        self.angle = if (-PI..=PI).contains(&angle) {
            angle
        } else {
            wrap_angle(angle)
        };
        self.clamp();
    }

    pub fn rotate_by(&mut self, delta: f32) {
        self.angle = wrap_angle(self.angle + delta);
        self.clamp();
    }

    /// 画面 uv `at` の下のキャンバスを動かさずに `factor` 倍する
    pub fn zoom_at(&mut self, at: Vec2, factor: f32) {
        let dr = self.rotate(at - vec2(0.5, 0.5));
        let anchor = self.center + dr / self.zoom;
        self.zoom = (self.zoom * factor).clamp(1.0, MAX_ZOOM);
        self.center = anchor - dr / self.zoom;
        self.clamp();
    }

    /// 画面 uv で `delta` だけ引いた分、キャンバスを動かす。全体表示・無回転では動かない
    pub fn pan(&mut self, delta: Vec2) {
        if !self.is_moved() {
            return;
        }
        self.center = self.center - self.rotate(delta) / self.zoom;
        self.clamp();
    }

    pub fn screen_to_canvas_uv(&self, uv: Vec2) -> Vec2 {
        self.center + self.rotate(uv - vec2(0.5, 0.5)) / self.zoom
    }

    pub fn canvas_uv_to_screen(&self, cuv: Vec2) -> Vec2 {
        rotate_uv((cuv - self.center) * self.zoom, -self.angle, self.aspect()) + vec2(0.5, 0.5)
    }

    /// 画面 uv → シミュのテクセル座標
    pub fn screen_to_texel(&self, uv: Vec2) -> Vec2 {
        self.screen_to_canvas_uv(uv) * self.size
    }

    /// [`Self::screen_to_texel`] の逆
    pub fn texel_to_screen(&self, texel: Vec2) -> Vec2 {
        self.canvas_uv_to_screen(texel / self.size)
    }

    fn rotate(&self, d: Vec2) -> Vec2 {
        rotate_uv(d, self.angle, self.aspect())
    }

    /// 回転時は隅がはみ出す前提で中心のみ [0,1] に留める(はみ出しは display が背景色)
    fn clamp(&mut self) {
        self.zoom = self.zoom.clamp(1.0, MAX_ZOOM);
        let half = 0.5 / self.zoom;
        let (lo, hi) = if self.angle == 0.0 {
            (half.min(0.5), (1.0 - half).max(0.5))
        } else {
            (0.0, 1.0)
        };
        self.center = self.center.clamp(Vec2::splat(lo), Vec2::splat(hi));
    }
}

/// uv の差分 `d` を角度 `angle` だけ回す(S⁻¹·R(θ)·S、S = diag(aspect, 1))。uv は縦横で尺度が違うので、
/// 縦横同じ尺度の空間で回して戻す
fn rotate_uv(d: Vec2, angle: f32, aspect: f32) -> Vec2 {
    let r = vec2(d.x * aspect, d.y).rotated(angle);
    vec2(r.x / aspect, r.y)
}

/// [−π, π] に収める(スライダー表示と往復のため)
fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 長方形のキャンバスでも、uv で回した差分はテクセル単位で見てただの回転(せん断にならない)
    #[test]
    fn rotate_uv_is_rotation_in_texels() {
        let (w, h) = (1664.0f32, 2352.0f32);
        let texel = |d: Vec2| vec2(d.x * w, d.y * h);
        for angle in [0.3f32, std::f32::consts::FRAC_PI_2, 2.5] {
            for d in [vec2(0.1, 0.0), vec2(0.0, 0.1), vec2(0.07, -0.04)] {
                let t = texel(d);
                let want = t.rotated(angle);
                let got = texel(rotate_uv(d, angle, w / h));
                assert!(
                    (got - want).length() < 1e-4 * t.length(),
                    "角度 {angle}: {t:?} → {got:?}(期待 {want:?})"
                );
            }
        }
    }

    #[test]
    fn screen_and_texel_round_trip() {
        let spec = CanvasSpec::same_grid(1664, 2352);
        let mut view = View::new(&spec);
        view.zoom_at(vec2(0.3, 0.7), 3.0);
        view.rotate_by(0.4);
        for uv in [vec2(0.2, 0.9), vec2(0.5, 0.5), vec2(1.0, 0.0)] {
            let back = view.texel_to_screen(view.screen_to_texel(uv));
            assert!(back.distance(uv) < 1e-4, "{uv:?} → {back:?}");
        }
    }

    #[test]
    fn zoom_keeps_point_under_cursor() {
        let mut view = View::new(&CanvasSpec::square(512));
        let at = vec2(0.25, 0.4);
        let before = view.screen_to_texel(at);
        view.zoom_at(at, 4.0);
        assert!(view.screen_to_texel(at).distance(before) < 1e-3);
        assert_eq!(view.zoom(), 4.0);
        view.zoom_at(at, 1000.0);
        assert_eq!(view.zoom(), MAX_ZOOM);
    }

    #[test]
    fn unmoved_view_does_not_pan() {
        let mut view = View::new(&CanvasSpec::square(512));
        view.pan(vec2(0.3, 0.0));
        assert_eq!(view.center(), vec2(0.5, 0.5));
        view.zoom_at(vec2(0.5, 0.5), 2.0);
        // 窓(半幅 0.25)がキャンバスからはみ出さない
        view.pan(vec2(-1.0, 0.0));
        assert_eq!(view.center().x, 0.75);
        view.rotate_by(std::f32::consts::PI * 1.5);
        assert!((view.angle() + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        view.reset();
        assert!(!view.is_moved());
    }
}
