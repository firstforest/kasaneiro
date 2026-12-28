use crate::CanvasSpec;
use geom::{Vec2, vec2};

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 32.0;
pub const ROTATE_STEP: f32 = std::f32::consts::PI / 12.0;

/// canvas_uv = center + S⁻¹·R(θ)·S·(画面uv − 0.5)·span(S = diag(横÷縦, 1))。display.wgsl の fs_main と同じ式
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    zoom: f32,
    center: Vec2,
    angle: f32,
    size: Vec2,
}

impl View {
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

    pub fn aspect(&self) -> f32 {
        self.size.x / self.size.y
    }

    pub fn is_moved(&self) -> bool {
        self.zoom != 1.0 || self.angle != 0.0
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.center = vec2(0.5, 0.5);
        self.angle = 0.0;
    }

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

    /// 全体表示をまたぐときは、そこで止めて true を返す
    pub fn zoom_at(&mut self, at: Vec2, factor: f32) -> bool {
        let dr = self.rotate(at - vec2(0.5, 0.5));
        let anchor = self.center + dr / self.zoom;
        let target = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let crosses_fit = (self.zoom - 1.0) * (target - 1.0) < 0.0;
        self.zoom = if crosses_fit { 1.0 } else { target };
        self.center = anchor - dr / self.zoom;
        self.clamp();
        crosses_fit
    }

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

    pub fn screen_to_texel(&self, uv: Vec2) -> Vec2 {
        self.screen_to_canvas_uv(uv) * self.size
    }

    pub fn texels_off_paper(&self, uv: Vec2) -> f32 {
        let texel = self.screen_to_texel(uv);
        texel.distance(texel.clamp(Vec2::splat(0.0), self.size))
    }

    /// 線分上の距離は谷が1つなので、3分探索で一番近い所に行き着く
    pub fn segment_texels_off_paper(&self, from: Vec2, to: Vec2) -> f32 {
        let off_paper = |t: f32| self.texels_off_paper(from + (to - from) * t);
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..32 {
            let third = (hi - lo) / 3.0;
            if off_paper(lo + third) <= off_paper(hi - third) {
                hi -= third;
            } else {
                lo += third;
            }
        }
        off_paper((lo + hi) / 2.0)
    }

    pub fn texel_to_screen(&self, texel: Vec2) -> Vec2 {
        self.canvas_uv_to_screen(texel / self.size)
    }

    fn rotate(&self, d: Vec2) -> Vec2 {
        rotate_uv(d, self.angle, self.aspect())
    }

    fn clamp(&mut self) {
        self.zoom = self.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let half = 0.5 / self.zoom;
        let (lo, hi) = if self.angle == 0.0 {
            (half.min(0.5), (1.0 - half).max(0.5))
        } else {
            (0.0, 1.0)
        };
        self.center = self.center.clamp(Vec2::splat(lo), Vec2::splat(hi));
    }
}

/// uv は縦横で尺度が違うので、縦横同じ尺度の空間で回して戻す
fn rotate_uv(d: Vec2, angle: f32, aspect: f32) -> Vec2 {
    let r = vec2(d.x * aspect, d.y).rotated(angle);
    vec2(r.x / aspect, r.y)
}

fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn rotated_portrait_view_keeps_shapes() {
        let size = vec2(1664.0, 2352.0);
        let mut view = View::new(&CanvasSpec::same_grid(1664, 2352));
        for angle in [0.4, std::f32::consts::FRAC_PI_2] {
            view.set_angle(angle);
            for moved in [vec2(300.0, 0.0), vec2(0.0, 300.0)] {
                let from = view.screen_to_texel(vec2(0.5, 0.5));
                let to = view.screen_to_texel(vec2(0.5, 0.5) + moved / size);
                let want = moved.rotated(angle);
                assert!(
                    (to - from).distance(want) < 0.1,
                    "角度 {angle}: {moved:?} → {:?}(期待 {want:?})",
                    to - from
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
    fn zooming_out_shrinks_canvas_and_keeps_it_centered() {
        let mut view = View::new(&CanvasSpec::same_grid(1664, 2352));
        view.zoom_at(vec2(0.9, 0.2), 0.5);
        assert_eq!(view.zoom(), 0.5);
        assert!(view.is_moved());
        view.pan(vec2(0.3, -0.2));
        assert_eq!(view.canvas_uv_to_screen(vec2(0.0, 0.0)), vec2(0.25, 0.25));
        assert_eq!(view.canvas_uv_to_screen(vec2(1.0, 1.0)), vec2(0.75, 0.75));
        view.zoom_at(vec2(0.5, 0.5), 0.001);
        assert_eq!(view.zoom(), MIN_ZOOM);
        view.reset();
        assert_eq!(view.zoom(), 1.0);
    }

    #[test]
    fn zooming_stops_once_at_full_view() {
        let mut view = View::new(&CanvasSpec::square(512));
        let at = vec2(0.5, 0.5);
        for (first, back) in [(4.0, 0.1), (0.3, 10.0)] {
            assert!(!view.zoom_at(at, first));
            assert!(view.zoom_at(at, back));
            assert!(!view.is_moved());
            assert!(!view.zoom_at(at, back));
            assert!(view.is_moved());
            view.reset();
        }
    }

    #[test]
    fn off_paper_distance_is_in_texels() {
        let mut view = View::new(&CanvasSpec::square(512));
        view.zoom_at(vec2(0.5, 0.5), 0.5);
        assert_eq!(view.texels_off_paper(vec2(0.3, 0.7)), 0.0);
        assert_eq!(view.texels_off_paper(vec2(0.125, 0.5)), 128.0);
        let nearest = |from, to| view.segment_texels_off_paper(from, to);
        assert_eq!(nearest(vec2(0.05, 0.5), vec2(0.95, 0.5)), 0.0);
        assert!((nearest(vec2(0.125, 0.0), vec2(0.125, 1.0)) - 128.0).abs() < 0.1);
        assert!((nearest(vec2(0.05, 0.5), vec2(0.125, 0.5)) - 128.0).abs() < 0.1);
        assert!(nearest(vec2(0.2, 0.4), vec2(0.4, 0.2)) < 0.1);
    }

    #[test]
    fn rotated_portrait_canvas_fits_when_zoomed_out() {
        let mut view = View::new(&CanvasSpec::same_grid(1664, 2352));
        view.set_angle(std::f32::consts::FRAC_PI_2);
        view.zoom_at(vec2(0.5, 0.5), 0.7);
        for x in [0.0, 1.0] {
            for y in [0.0, 1.0] {
                let corner = view.canvas_uv_to_screen(vec2(x, y));
                assert_eq!(corner, corner.clamp(Vec2::splat(0.0), Vec2::splat(1.0)));
            }
        }
    }

    #[test]
    fn unmoved_view_does_not_pan() {
        let mut view = View::new(&CanvasSpec::square(512));
        view.pan(vec2(0.3, 0.0));
        assert_eq!(view.center(), vec2(0.5, 0.5));
        view.zoom_at(vec2(0.5, 0.5), 2.0);
        view.pan(vec2(-1.0, 0.0));
        assert_eq!(view.center().x, 0.75);
        view.rotate_by(std::f32::consts::PI * 1.5);
        assert!((view.angle() + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        view.reset();
        assert!(!view.is_moved());
    }
}
