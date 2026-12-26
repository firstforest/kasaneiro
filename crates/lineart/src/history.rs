//! 線画(鉛筆・ペン・ハイライト)の多段 Undo/Redo 履歴。
//!
//! ラスタ線画は流体シミュを通らないので、ストロークを決定論的に再ラスタライズできる。そのため記録するのは
//! splat 列でなく**補間前の生ポインタ点+描画時の実効 SimParams**(後でスライダーを変えても過去の線の形は変わらない)。
//! 履歴は3種の線画で1本の時系列。Undo は対象テクスチャを履歴の起点の絵(作品を読み込んだ直後の線画。無ければゼロ)へ
//! 戻し、その target の最後のクリアより後の操作だけを順に引き直す(他の線種は無傷)。

use crate::LineLayer;
use crate::LineTransform;
use ::brush::Splat;
use ::brush::{LineSmoother, StrokeState};
use params::SimParams;
use std::sync::Arc;

#[derive(Clone)]
pub struct RasterStroke {
    /// 消しゴムも同じ target(減算として引き直す)
    pub target: LineLayer,
    /// 描き始めの実効 SimParams。再ラスタライズはこの値で linesplat を回す
    pub params: SimParams,
    /// 途中で変わった SimParams と、それが効き始める点の番号(`points.len()` なら離したときの抜きだけに効く)
    pub params_changes: Vec<(usize, SimParams)>,
    /// 生ポインタ点(テクセル座標, 筆圧)。再生時に StrokeState で補間し直す
    pub points: Vec<([f32; 2], f32)>,
    /// 操作の種類。線以外(クリア・範囲の変形)は points が空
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
    /// 消しゴムを含む
    Stroke,
    /// レイヤーのクリア。適用 = その target をゼロにする
    Clear,
    /// 範囲の拡大縮小・移動。適用 = その時点の target を変形する
    Transform(LineTransform),
}

#[derive(Default)]
pub struct LineHistory {
    /// 古い順
    done: Vec<RasterStroke>,
    /// Undo で取り消した分(新しい Redo が先頭に来るよう push/pop で末尾を使う)
    redo: Vec<RasterStroke>,
    /// 描画中のストローク(Down〜Up の間、生ポインタ点を溜める)
    building: Option<RasterStroke>,
    /// 履歴の起点の絵([鉛筆, ペン, ハイライト]、レンダ格子)。作品を読み込んだ直後の線画で、
    /// 引き直しはここから始める。空のレイヤーは None(ゼロから引き直す)
    base: [Option<Arc<Vec<f32>>>; 3],
}

impl LineHistory {
    /// ストローク開始(Down)。描画時の実効パラメータをスナップショットする
    pub fn begin(&mut self, target: LineLayer, params: SimParams) {
        self.building = Some(RasterStroke {
            target,
            params,
            params_changes: Vec::new(),
            points: Vec::new(),
            op: LineOp::Stroke,
        });
    }

    /// レイヤーのクリアを1件として積む(Redo 履歴は破棄する)。テクスチャは呼び出し側がゼロにする
    pub fn push_clear(&mut self, target: LineLayer) {
        self.push_op(target, LineOp::Clear);
    }

    /// 範囲の変形を1件として積む(Redo 履歴は破棄する)。テクスチャは呼び出し側が変形済み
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

    /// 最後のクリアの次の位置(クリアが無ければ None)
    fn after_last_clear(&self, target: LineLayer) -> Option<usize> {
        self.done
            .iter()
            .rposition(|s| s.target == target && s.op == LineOp::Clear)
            .map(|i| i + 1)
    }

    /// target のテクスチャを引き直すのに使う操作(最後のクリアより後、古い順)
    pub fn live_strokes(&self, target: LineLayer) -> impl Iterator<Item = &RasterStroke> {
        let start = self.after_last_clear(target).unwrap_or(0);
        self.done[start..]
            .iter()
            .filter(move |s| s.target == target)
    }

    /// target の引き直しを始める絵。None ならゼロから(起点の絵が無いか、クリアを挟んでいる)
    pub fn redraw_base(&self, target: LineLayer) -> Option<Arc<Vec<f32>>> {
        match self.after_last_clear(target) {
            Some(_) => None,
            None => self.base[target.index()].clone(),
        }
    }

    /// 履歴を捨て、いまの線画([鉛筆, ペン, ハイライト])を起点の絵にする(作品の読込)
    pub fn reset_with_base(&mut self, lines: [Vec<f32>; 3]) {
        self.clear();
        self.base = lines.map(|l| l.iter().any(|&v| v != 0.0).then(|| Arc::new(l)));
    }

    /// 描画中の生ポインタ点を1つ足す(補間前。テクセル座標+筆圧)
    pub fn push_point(&mut self, pos: [f32; 2], pressure: f32, params: &SimParams) {
        if let Some(b) = &mut self.building {
            b.params_now(params);
            b.points.push((pos, pressure));
        }
    }

    /// 点があれば履歴へ積み、Redo 履歴を破棄する。確定したストロークはすでにテクスチャへライブ描画済み。
    /// 実際に1本積んだら true(統一 undo スタックへ Line マーカーを積むかの判断に使う)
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

    /// 最後の操作を Redo へ移す。引き直す線画レイヤーを返す
    pub fn undo(&mut self) -> Option<LineLayer> {
        let stroke = self.done.pop()?;
        let target = stroke.target;
        self.redo.push(stroke);
        Some(target)
    }

    /// Redo の先頭を履歴へ戻す。適用し直す操作を返す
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

    /// キャンバスリセット時に履歴も全消去する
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

/// 1ストロークのうち、同じ SimParams で引く区間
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

        // クリアを取り消せば、その前の線がまた引き直しの対象に戻る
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
        // クリアを元に戻せば、また読み込んだ線画から引き直す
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
