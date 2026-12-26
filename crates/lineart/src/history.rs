//! 後でスライダーを変えても過去の線の形が変わらないよう、splat 列でなく補間前の生ポインタ点と描画時の実効 SimParams を記録する

use crate::LineLayer;
use crate::LineTransform;
use ::brush::Splat;
use ::brush::{LineSmoother, StrokeState};
use params::SimParams;
use std::sync::Arc;

#[derive(Clone)]
pub struct RasterStroke {
    pub target: LineLayer,
    pub params: SimParams,
    /// 値が効き始める点の番号。`points.len()` なら離したときの抜きだけに効く
    pub params_changes: Vec<(usize, SimParams)>,
    pub points: Vec<([f32; 2], f32)>,
    /// 線以外は points が空
    pub op: LineOp,
}

impl RasterStroke {
    fn params_now(&mut self, params: &SimParams) {
        let last = self.params_changes.last().map_or(&self.params, |(_, p)| p);
        if last != params {
            self.params_changes.push((self.points.len(), *params));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum LineOp {
    Stroke,
    Clear,
    Transform(LineTransform),
}

#[derive(Default)]
pub struct LineHistory {
    done: Vec<RasterStroke>,
    redo: Vec<RasterStroke>,
    building: Option<RasterStroke>,
    /// 作品を読み込んだ直後の線画([`LineLayer::index`] の順)。引き直しはここから始める
    base: [Option<Arc<Vec<f32>>>; 3],
}

impl LineHistory {
    pub fn begin(&mut self, target: LineLayer, params: SimParams) {
        self.building = Some(RasterStroke {
            target,
            params,
            params_changes: Vec::new(),
            points: Vec::new(),
            op: LineOp::Stroke,
        });
    }

    /// テクスチャは呼び出し側がゼロにする
    pub fn push_clear(&mut self, target: LineLayer) {
        self.push_op(target, LineOp::Clear);
    }

    /// テクスチャは呼び出し側が変形済み
    pub fn push_transform(&mut self, target: LineLayer, transform: LineTransform) {
        self.push_op(target, LineOp::Transform(transform));
    }

    fn push_op(&mut self, target: LineLayer, op: LineOp) {
        self.done.push(RasterStroke {
            target,
            params: SimParams::default(),
            params_changes: Vec::new(),
            points: Vec::new(),
            op,
        });
        self.redo.clear();
    }

    fn after_last_clear(&self, target: LineLayer) -> Option<usize> {
        self.done
            .iter()
            .rposition(|s| s.target == target && s.op == LineOp::Clear)
            .map(|i| i + 1)
    }

    pub fn live_strokes(&self, target: LineLayer) -> impl Iterator<Item = &RasterStroke> {
        let start = self.after_last_clear(target).unwrap_or(0);
        self.done[start..]
            .iter()
            .filter(move |s| s.target == target)
    }

    pub fn redraw_base(&self, target: LineLayer) -> Option<Arc<Vec<f32>>> {
        match self.after_last_clear(target) {
            Some(_) => None,
            None => self.base[target.index()].clone(),
        }
    }

    pub fn reset_with_base(&mut self, lines: [Vec<f32>; 3]) {
        self.clear();
        self.base = lines.map(|l| l.iter().any(|&v| v != 0.0).then(|| Arc::new(l)));
    }

    pub fn push_point(&mut self, pos: [f32; 2], pressure: f32, params: &SimParams) {
        if let Some(b) = &mut self.building {
            b.params_now(params);
            b.points.push((pos, pressure));
        }
    }

    /// 確定したストロークはすでにテクスチャへライブ描画済み
    pub fn finish(&mut self, params: &SimParams) -> bool {
        if let Some(mut b) = self.building.take()
            && !b.points.is_empty()
        {
            b.params_now(params);
            self.done.push(b);
            self.redo.clear();
            return true;
        }
        false
    }

    pub fn undo(&mut self) -> Option<LineLayer> {
        let stroke = self.done.pop()?;
        let target = stroke.target;
        self.redo.push(stroke);
        Some(target)
    }

    pub fn redo(&mut self) -> Option<&RasterStroke> {
        let stroke = self.redo.pop()?;
        self.done.push(stroke);
        self.done.last()
    }

    pub fn drop_redo(&mut self) {
        self.redo.clear();
    }

    pub fn undo_count(&self) -> usize {
        self.done.len()
    }

    pub fn redo_count(&self) -> usize {
        self.redo.len()
    }

    pub fn clear(&mut self) {
        self.done.clear();
        self.redo.clear();
        self.building = None;
        self.base = Default::default();
    }
}

pub struct LineStroke {
    state: StrokeState,
    smoother: Option<LineSmoother>,
}

impl LineStroke {
    pub fn new(target: LineLayer, params: &SimParams) -> Self {
        Self {
            state: StrokeState::default(),
            smoother: (target == LineLayer::Pen).then(|| {
                LineSmoother::new(params.pen_smooth, params.pen_smooth_speed, params.pen_tail)
            }),
        }
    }

    pub fn push(&mut self, pos: [f32; 2], pressure: f32, params: &SimParams, out: &mut Vec<Splat>) {
        match &mut self.smoother {
            Some(smoother) => {
                let mut points = Vec::new();
                smoother.push(pos, pressure, &mut points);
                self.add(points, params, out);
            }
            None => self.add(vec![(pos, pressure)], params, out),
        }
    }

    pub fn finish(mut self, params: &SimParams, out: &mut Vec<Splat>) {
        if let Some(mut smoother) = self.smoother.take() {
            let mut points = Vec::new();
            smoother.finish(&mut points);
            self.add(points, params, out);
        }
    }

    fn add(&mut self, points: Vec<([f32; 2], f32)>, params: &SimParams, out: &mut Vec<Splat>) {
        let base = params.line_radius(params.line_mode, params.line_eraser == 1);
        for (pos, pressure) in points {
            self.state
                .add_motion(pos, pressure, |p| params.splat_spacing(base, p), out);
        }
    }
}

pub type LineSegment = (SimParams, Vec<Splat>);

/// 最初の区間は空でも残す
pub fn stroke_splats(stroke: &RasterStroke) -> Vec<LineSegment> {
    let mut line = LineStroke::new(stroke.target, &stroke.params);
    let mut done = Vec::new();
    let mut params = stroke.params;
    let mut out = Vec::new();
    let mut drawn = 0;
    for &(start, changed) in &stroke.params_changes {
        for &(pos, pressure) in &stroke.points[drawn..start] {
            line.push(pos, pressure, &params, &mut out);
        }
        drawn = start;
        done.push((params, std::mem::take(&mut out)));
        params = changed;
    }
    for &(pos, pressure) in &stroke.points[drawn..] {
        line.push(pos, pressure, &params, &mut out);
    }
    line.finish(&params, &mut out);
    done.push((params, out));
    let mut first = true;
    done.retain(|(_, splats)| std::mem::take(&mut first) || !splats.is_empty());
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(history: &mut LineHistory, target: LineLayer, x: f32) {
        history.begin(target, SimParams::default());
        history.push_point([x, 0.0], 1.0, &SimParams::default());
        history.finish(&SimParams::default());
    }

    #[test]
    fn redraw_follows_params_changed_during_stroke() {
        let draw = SimParams {
            line_mode: LineLayer::Pen.line_mode(),
            ..SimParams::default()
        };
        let erase = SimParams {
            line_eraser: 1,
            ..draw
        };
        for used in [
            vec![draw, draw, erase, erase, draw, draw],
            vec![draw, draw, draw, draw, draw, erase],
            vec![draw; 6],
        ] {
            let mut h = LineHistory::default();
            let mut line = LineStroke::new(LineLayer::Pen, &used[0]);
            let mut live: Vec<LineSegment> = Vec::new();
            let mut add = |params: SimParams, splats: Vec<Splat>| match live.last_mut() {
                Some((p, all)) if *p == params => all.extend(splats),
                _ if splats.is_empty() => {}
                _ => live.push((params, splats)),
            };
            h.begin(LineLayer::Pen, used[0]);
            for (i, params) in used[..5].iter().enumerate() {
                let pos = [i as f32 * 20.0, 0.0];
                let mut out = Vec::new();
                line.push(pos, 1.0, params, &mut out);
                h.push_point(pos, 1.0, params);
                add(*params, out);
            }
            let mut out = Vec::new();
            line.finish(&used[5], &mut out);
            add(used[5], out);
            assert!(h.finish(&used[5]));
            let redrawn = stroke_splats(&h.done[0]);
            assert_eq!(format!("{redrawn:?}"), format!("{live:?}"));
        }
    }

    #[test]
    fn live_strokes_start_after_last_clear_of_same_target() {
        let mut h = LineHistory::default();
        draw(&mut h, LineLayer::Pen, 1.0);
        draw(&mut h, LineLayer::Pencil, 2.0);
        h.push_clear(LineLayer::Pen);
        draw(&mut h, LineLayer::Pen, 3.0);
        h.push_clear(LineLayer::Highlight);
        draw(&mut h, LineLayer::Pen, 4.0);

        let xs = |h: &LineHistory, t| -> Vec<f32> {
            h.live_strokes(t).map(|s| s.points[0].0[0]).collect()
        };
        assert_eq!(xs(&h, LineLayer::Pen), [3.0, 4.0]);
        assert_eq!(xs(&h, LineLayer::Pencil), [2.0]);
        assert!(xs(&h, LineLayer::Highlight).is_empty());

        h.done
            .retain(|s| !(s.op == LineOp::Clear && s.target == LineLayer::Pen));
        assert_eq!(xs(&h, LineLayer::Pen), [1.0, 3.0, 4.0]);
    }

    #[test]
    fn push_clear_drops_redo() {
        let mut h = LineHistory::default();
        draw(&mut h, LineLayer::Pen, 1.0);
        assert_eq!(h.undo(), Some(LineLayer::Pen));
        h.push_clear(LineLayer::Pen);
        assert!(h.redo.is_empty());
    }

    #[test]
    fn redraw_base_follows_load_and_clear() {
        let mut h = LineHistory::default();
        assert!(h.redraw_base(LineLayer::Pencil).is_none());
        h.reset_with_base([vec![0.0, 0.5], vec![0.0, 0.0], vec![1.0, 0.0]]);
        assert_eq!(*h.redraw_base(LineLayer::Pencil).unwrap(), vec![0.0, 0.5]);
        assert!(h.redraw_base(LineLayer::Pen).is_none());
        assert!(h.redraw_base(LineLayer::Highlight).is_some());

        h.push_clear(LineLayer::Pencil);
        assert!(h.redraw_base(LineLayer::Pencil).is_none());
        assert!(h.redraw_base(LineLayer::Highlight).is_some());
        assert_eq!(h.undo(), Some(LineLayer::Pencil));
        assert!(h.redraw_base(LineLayer::Pencil).is_some());

        h.clear();
        assert!(h.redraw_base(LineLayer::Highlight).is_none());
    }

    #[test]
    fn transform_is_replayed_after_last_clear() {
        let t = LineTransform {
            src: [0.0, 0.0, 10.0, 10.0],
            dst: [5.0, 5.0, 10.0, 10.0],
            angle: 0.0,
        };
        let mut h = LineHistory::default();
        h.push_transform(LineLayer::Pen, t);
        h.push_clear(LineLayer::Pen);
        h.push_transform(LineLayer::Pencil, t);
        h.push_transform(LineLayer::Pen, t);
        let pen: Vec<LineOp> = h.live_strokes(LineLayer::Pen).map(|s| s.op).collect();
        assert!(pen == [LineOp::Transform(t)]);
        assert_eq!(h.live_strokes(LineLayer::Pencil).count(), 1);
    }
}
