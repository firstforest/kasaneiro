//! 線画(鉛筆・ペン・ハイライト)の多段 Undo/Redo 履歴(M4.5d)。
//!
//! ラスタ線画は流体シミュを通らないので、**ストロークを決定論的に再ラスタライズ**できる:
//! Undo = 対象テクスチャを履歴の起点の絵(作品を読み込んだ直後の線画。無ければゼロ)へ戻して
//! 残りの操作を引き直す / Redo = 取り消し分を再適用。
//! そのため記録するのは splat 列でなく**補間前の生ポインタ点+描画時の実効 SimParams**。
//! スライダー(半径・筆圧マッピング)を後で変えても、過去の線は保存済みパラメータで
//! 引き直されるので形が変わらない(H5 の「現在のパラメータで再生」とは目的が逆)。
//!
//! 履歴は鉛筆/ペン/ハイライトを1本の時系列で持つ。Undo で消えるのは末尾の1本で、
//! その target のテクスチャだけを起点へ戻して再ラスタライズする(他の線種は無傷)。
//! 「このレイヤーをクリア」と範囲の変形(拡大縮小・移動)も1件として積む([`LineOp`]、点なし)。
//! 引き直しはその target の最後のクリアより後の操作だけを使う(クリアを挟めばゼロから)。
//! 変形は「その時点のテクスチャ」に掛ける決定論的な操作なので、線と同じく順に適用し直せる。

use crate::gpu::LineTarget;
use paint_core::brush::{LineSmoother, StrokeState};
use paint_core::sim::{LineTransform, SimParams, Splat};
use std::sync::Arc;

/// ラスタ線画の1ストローク。再ラスタライズのため生ポインタ点+実効パラメータを持つ。
#[derive(Clone)]
pub struct RasterStroke {
    /// 描画先(鉛筆 / ペン / ハイライト)。消しゴムも同じ target(減算として引き直す)
    pub target: LineTarget,
    /// 描画時点の実効 SimParams のスナップショット。再ラスタライズはこの値で linesplat を回す
    /// (linesplat が読む line_mode / line_eraser / 各半径・濃さ / 筆圧マッピングを保存する)
    pub params: SimParams,
    /// 生ポインタ点(テクセル座標, 筆圧)。再生時に StrokeState で補間し直す
    pub points: Vec<([f32; 2], f32)>,
    /// 操作の種類。線以外(クリア・範囲の変形)は points が空
    pub op: LineOp,
}

/// 線画の履歴1件の種類
#[derive(Clone, Copy, PartialEq)]
pub enum LineOp {
    /// 線(消しゴムを含む)
    Stroke,
    /// レイヤーのクリア。適用 = その target をゼロにする
    Clear,
    /// 範囲の拡大縮小・移動。適用 = その時点の target を変形する
    Transform(LineTransform),
}

/// 線画の多段 Undo/Redo 履歴。鉛筆/ペン/ハイライト共通の1本の時系列。
#[derive(Default)]
pub struct LineHistory {
    /// 適用済みストローク(古い順)
    pub done: Vec<RasterStroke>,
    /// Undo で取り消した分(新しい Redo が先頭に来るよう push/pop で末尾を使う)
    pub redo: Vec<RasterStroke>,
    /// 描画中のストローク(Down〜Up の間、生ポインタ点を溜める)
    building: Option<RasterStroke>,
    /// 履歴の起点の絵([鉛筆, ペン, ハイライト]、レンダ格子)。作品を読み込んだ直後の線画で、
    /// 引き直しはここから始める。空のレイヤーは None(ゼロから引き直す)
    base: [Option<Arc<Vec<f32>>>; 3],
}

impl LineHistory {
    /// ストローク開始(Down)。描画時の実効パラメータをスナップショットする
    pub fn begin(&mut self, target: LineTarget, params: SimParams) {
        self.building = Some(RasterStroke {
            target,
            params,
            points: Vec::new(),
            op: LineOp::Stroke,
        });
    }

    /// レイヤーのクリアを1件として積む(Redo 履歴は破棄する)。テクスチャは呼び出し側がゼロにする
    pub fn push_clear(&mut self, target: LineTarget) {
        self.push_op(target, LineOp::Clear);
    }

    /// 範囲の変形を1件として積む(Redo 履歴は破棄する)。テクスチャは呼び出し側が変形済み
    pub fn push_transform(&mut self, target: LineTarget, transform: LineTransform) {
        self.push_op(target, LineOp::Transform(transform));
    }

    fn push_op(&mut self, target: LineTarget, op: LineOp) {
        self.done.push(RasterStroke {
            target,
            params: SimParams::default(),
            points: Vec::new(),
            op,
        });
        self.redo.clear();
    }

    /// 最後のクリアの次の位置(クリアが無ければ None)
    fn after_last_clear(&self, target: LineTarget) -> Option<usize> {
        self.done
            .iter()
            .rposition(|s| s.target == target && s.op == LineOp::Clear)
            .map(|i| i + 1)
    }

    /// target のテクスチャを引き直すのに使う操作(最後のクリアより後、古い順)
    pub fn live_strokes(&self, target: LineTarget) -> impl Iterator<Item = &RasterStroke> {
        let start = self.after_last_clear(target).unwrap_or(0);
        self.done[start..]
            .iter()
            .filter(move |s| s.target == target)
    }

    /// target の引き直しを始める絵。None ならゼロから(起点の絵が無いか、クリアを挟んでいる)
    pub fn redraw_base(&self, target: LineTarget) -> Option<Arc<Vec<f32>>> {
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
    pub fn push_point(&mut self, pos: [f32; 2], pressure: f32) {
        if let Some(b) = &mut self.building {
            b.points.push((pos, pressure));
        }
    }

    /// ストローク確定(Up)。点があれば履歴へ積み、Redo 履歴を破棄する。
    /// 確定したストロークはすでにテクスチャへライブ描画済み(再ラスタライズ不要)。
    /// 実際に1本積んだら true(統一 undo スタックへ Line マーカーを積むかの判断に使う。M6)
    pub fn finish(&mut self) -> bool {
        if let Some(b) = self.building.take()
            && !b.points.is_empty()
        {
            self.done.push(b);
            self.redo.clear();
            return true;
        }
        false
    }

    /// キャンバスリセット時に履歴も全消去する
    pub fn clear(&mut self) {
        self.done.clear();
        self.redo.clear();
        self.building = None;
        self.base = Default::default();
    }
}

/// 線画ストロークの手ぶれ補正。清書ペンだけに掛ける(下書き鉛筆・ハイライトは入力点をそのまま使う)。
/// ライブ描画と引き直しの両方がこれで作るので、同じ生ポインタ点から同じ線になる
pub fn line_smoother(target: LineTarget, params: &SimParams) -> Option<LineSmoother> {
    (target == LineTarget::Pen)
        .then(|| LineSmoother::new(params.pen_smooth, params.pen_smooth_speed, params.pen_tail))
}

/// ストロークの生ポインタ点を保存済みパラメータで補間し、linesplat へ渡す splat 列にする。
/// ライブ描画(app::apply_pointer_events)と同じ手ぶれ補正・間隔(実効半径×0.25)で引き直すので、
/// max 蓄積の描画は完全一致、減算(消しゴム)も概ね一致する。
pub fn stroke_splats(stroke: &RasterStroke) -> Vec<Splat> {
    let base = stroke
        .params
        .line_radius(stroke.params.line_mode, stroke.params.line_eraser == 1);
    let spacing = |p| stroke.params.splat_spacing(base, p);
    let mut smoother = line_smoother(stroke.target, &stroke.params);
    let mut state = StrokeState::default();
    state.begin();
    let mut out = Vec::new();
    let mut points = Vec::new();
    for &(pos, pressure) in &stroke.points {
        // ライブ描画と同じ補間。GPU へ流すときは rasterize_line が連続する splat の塊ごとに分けて dispatch する
        match &mut smoother {
            Some(smoother) => smoother.push(pos, pressure, &mut points),
            None => points.push((pos, pressure)),
        }
        for (pos, pressure) in points.drain(..) {
            state.add_motion(pos, pressure, spacing, &mut out);
        }
    }
    if let Some(smoother) = &mut smoother {
        smoother.finish(&mut points);
        for (pos, pressure) in points.drain(..) {
            state.add_motion(pos, pressure, spacing, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(history: &mut LineHistory, target: LineTarget, x: f32) {
        history.begin(target, SimParams::default());
        history.push_point([x, 0.0], 1.0);
        history.finish();
    }

    /// 引き直しはその target の最後のクリアより後だけ。他の target のクリアには影響されない
    #[test]
    fn live_strokes_start_after_last_clear_of_same_target() {
        let mut h = LineHistory::default();
        draw(&mut h, LineTarget::Pen, 1.0);
        draw(&mut h, LineTarget::Pencil, 2.0);
        h.push_clear(LineTarget::Pen);
        draw(&mut h, LineTarget::Pen, 3.0);
        h.push_clear(LineTarget::Highlight);
        draw(&mut h, LineTarget::Pen, 4.0);

        let xs = |h: &LineHistory, t| -> Vec<f32> {
            h.live_strokes(t).map(|s| s.points[0].0[0]).collect()
        };
        assert_eq!(xs(&h, LineTarget::Pen), [3.0, 4.0]);
        assert_eq!(xs(&h, LineTarget::Pencil), [2.0]);
        assert!(xs(&h, LineTarget::Highlight).is_empty());

        // クリアを取り消せば、その前の線がまた引き直しの対象に戻る
        h.done
            .retain(|s| !(s.op == LineOp::Clear && s.target == LineTarget::Pen));
        assert_eq!(xs(&h, LineTarget::Pen), [1.0, 3.0, 4.0]);
    }

    #[test]
    fn push_clear_drops_redo() {
        let mut h = LineHistory::default();
        draw(&mut h, LineTarget::Pen, 1.0);
        let stroke = h.done.pop().unwrap();
        h.redo.push(stroke);
        h.push_clear(LineTarget::Pen);
        assert!(h.redo.is_empty());
    }

    /// 引き直しの起点: 読み込んだ線画があるレイヤーはそこから、空のレイヤーとクリアを挟んだ
    /// レイヤーはゼロから。履歴を全消去すると起点も消える
    #[test]
    fn redraw_base_follows_load_and_clear() {
        let mut h = LineHistory::default();
        assert!(h.redraw_base(LineTarget::Pencil).is_none());
        h.reset_with_base([vec![0.0, 0.5], vec![0.0, 0.0], vec![1.0, 0.0]]);
        assert_eq!(*h.redraw_base(LineTarget::Pencil).unwrap(), vec![0.0, 0.5]);
        assert!(h.redraw_base(LineTarget::Pen).is_none());
        assert!(h.redraw_base(LineTarget::Highlight).is_some());

        h.push_clear(LineTarget::Pencil);
        assert!(h.redraw_base(LineTarget::Pencil).is_none());
        assert!(h.redraw_base(LineTarget::Highlight).is_some());
        // クリアを元に戻せば、また読み込んだ線画から引き直す
        let clear = h.done.pop().unwrap();
        h.redo.push(clear);
        assert!(h.redraw_base(LineTarget::Pencil).is_some());

        h.clear();
        assert!(h.redraw_base(LineTarget::Highlight).is_none());
    }

    /// 範囲の変形はクリアと同じく点のない1件として積まれ、引き直しの対象に入る
    #[test]
    fn transform_is_replayed_after_last_clear() {
        let t = LineTransform {
            src: [0.0, 0.0, 10.0, 10.0],
            dst: [5.0, 5.0, 10.0, 10.0],
            angle: 0.0,
        };
        let mut h = LineHistory::default();
        h.push_transform(LineTarget::Pen, t);
        h.push_clear(LineTarget::Pen);
        h.push_transform(LineTarget::Pencil, t);
        h.push_transform(LineTarget::Pen, t);
        let pen: Vec<LineOp> = h.live_strokes(LineTarget::Pen).map(|s| s.op).collect();
        assert!(pen == [LineOp::Transform(t)]);
        assert_eq!(h.live_strokes(LineTarget::Pencil).count(), 1);
    }
}
