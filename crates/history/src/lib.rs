//! 元に戻す / やり直すの履歴。水彩と線画を1本の操作順で持ち、Ctrl+Z を最後の操作の種類で振り分ける。
//!
//! - 線画: 操作そのもの([`LineHistory`])を多段で持ち、Undo は引き直し、Redo もできる
//! - 水彩: 退避は GPU テクスチャ1組だけなので**最新の1件だけ**戻せ、Redo はない。新しい水彩の操作で
//!   退避が上書きされると古い水彩の印は無効になり、線画の Redo も捨てる(順序が破綻しないように)

use lineart::{LineHistory, LineLayer, LineTransform, RasterStroke};
use params::SimParams;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UndoKind {
    Line,
    Wet,
}

#[derive(Default)]
pub struct History {
    lines: LineHistory,
    /// 古い順
    order: Vec<UndoKind>,
    /// 水彩に何か載っているかもしれない間 true。空のまま続けてクリアすると、空の状態で1段の退避を
    /// 上書きして元に戻すで消した絵が戻らなくなり、空のまま乾かすと空の層が増えるので、どちらも許さない
    wet_filled: bool,
    /// 水彩の退避を取ったときの `wet_filled`
    wet_filled_before: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.order.is_empty()
    }

    /// 次の Undo で戻る操作の種類
    pub fn next_undo(&self) -> Option<UndoKind> {
        self.order.last().copied()
    }

    /// 水彩をクリア・乾かす(固定)できるか
    pub fn wet_filled(&self) -> bool {
        self.wet_filled
    }

    /// キャンバスを作り直す・全部消す
    pub fn clear(&mut self) {
        self.lines.clear();
        self.order.clear();
        self.wet_filled = false;
    }

    /// 作品を読み込んだ: 履歴を捨て、いまの線画([鉛筆, ペン, ハイライト])を引き直しの起点にする
    pub fn reset_with_base(&mut self, lines: [Vec<f32>; 3]) {
        self.clear();
        self.lines.reset_with_base(lines);
        self.wet_filled = true;
    }

    /// 水彩のストロークを描き終えた(描き始めに退避を取ってある)
    pub fn wet_stroke_finished(&mut self) {
        self.push_wet();
        self.wet_filled_before = self.wet_filled;
        self.wet_filled = true;
    }

    /// 水彩レイヤーを空にした(空にする前に退避を取ってある)
    pub fn wet_layer_cleared(&mut self) {
        self.push_wet();
        self.wet_filled_before = self.wet_filled;
        self.wet_filled = false;
    }

    /// 乾かす(固定): 水彩は乾いた層へ移って空になり、水彩の Undo はできなくなる
    pub fn wet_baked(&mut self) {
        self.wet_dried();
        self.wet_filled = false;
    }

    /// 記録の再生など、筆のストロークの外で水彩に色が載る
    pub fn wet_painted_elsewhere(&mut self) {
        self.wet_filled = true;
    }

    /// にじみを止める: 水彩を退避と別の経路で書き替えたので、水彩の Undo はできなくなる
    pub fn wet_dried(&mut self) {
        self.order.retain(|k| *k != UndoKind::Wet);
    }

    /// 全体を濡らした: 水彩の Undo はできなくなり、水彩はもう空ではない
    pub fn wet_rewetted(&mut self) {
        self.wet_dried();
        self.wet_filled = true;
    }

    /// 線画のストロークを描き始めた。描画時の実効パラメータを引き直しのために残す
    pub fn line_stroke_started(&mut self, target: LineLayer, params: SimParams) {
        self.lines.begin(target, params);
    }

    /// 描画中の生ポインタ点を1つ足す(補間前。テクセル座標+筆圧)
    pub fn push_line_point(&mut self, pos: [f32; 2], pressure: f32, params: &SimParams) {
        self.lines.push_point(pos, pressure, params);
    }

    /// 描き終えた線画のストロークを積む。点が1つもなければ積まずに false
    pub fn line_stroke_finished(&mut self, params: &SimParams) -> bool {
        let pushed = self.lines.finish(params);
        if pushed {
            self.order.push(UndoKind::Line);
        }
        pushed
    }

    pub fn line_cleared(&mut self, target: LineLayer) {
        self.lines.push_clear(target);
        self.order.push(UndoKind::Line);
    }

    pub fn line_transformed(&mut self, target: LineLayer, transform: LineTransform) {
        self.lines.push_transform(target, transform);
        self.order.push(UndoKind::Line);
    }

    /// 最後の水彩の操作を取り消した(退避を書き戻した)
    pub fn wet_undone(&mut self) {
        self.wet_filled = self.wet_filled_before;
        self.remove_last(UndoKind::Wet);
    }

    /// 最後の線画の操作を Redo へ移す。引き直す線画レイヤーを返す
    /// (起点は [`Self::redraw_base`]、操作は [`Self::live_strokes`])
    pub fn undo_line(&mut self) -> Option<LineLayer> {
        let target = self.lines.undo()?;
        self.remove_last(UndoKind::Line);
        Some(target)
    }

    /// Redo の先頭を履歴へ戻す。適用し直す操作を返す
    pub fn redo_line(&mut self) -> Option<&RasterStroke> {
        let stroke = self.lines.redo()?;
        self.order.push(UndoKind::Line);
        Some(stroke)
    }

    pub fn can_redo(&self) -> bool {
        self.lines.redo_count() > 0
    }

    pub fn line_undo_count(&self) -> usize {
        self.lines.undo_count()
    }

    pub fn line_redo_count(&self) -> usize {
        self.lines.redo_count()
    }

    /// target の引き直しを始める絵。None ならゼロから
    pub fn redraw_base(&self, target: LineLayer) -> Option<Arc<Vec<f32>>> {
        self.lines.redraw_base(target)
    }

    /// target の引き直しに使う操作(古い順)
    pub fn live_strokes(&self, target: LineLayer) -> impl Iterator<Item = &RasterStroke> {
        self.lines.live_strokes(target)
    }

    fn push_wet(&mut self) {
        self.order.retain(|k| *k != UndoKind::Wet);
        self.order.push(UndoKind::Wet);
        self.lines.drop_redo();
    }

    fn remove_last(&mut self, kind: UndoKind) {
        if let Some(pos) = self.order.iter().rposition(|k| *k == kind) {
            self.order.remove(pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(h: &mut History, target: LineLayer) {
        h.line_stroke_started(target, SimParams::default());
        h.push_line_point([1.0, 2.0], 1.0, &SimParams::default());
        assert!(h.line_stroke_finished(&SimParams::default()));
    }

    #[test]
    fn only_latest_wet_operation_is_undoable() {
        let mut h = History::default();
        h.wet_stroke_finished();
        draw(&mut h, LineLayer::Pen);
        h.wet_stroke_finished();
        assert_eq!(h.order, [UndoKind::Line, UndoKind::Wet]);
        h.wet_undone();
        assert_eq!(h.next_undo(), Some(UndoKind::Line));
        h.wet_dried();
        assert_eq!(h.next_undo(), Some(UndoKind::Line));
    }

    #[test]
    fn wet_operation_drops_line_redo() {
        let mut h = History::default();
        draw(&mut h, LineLayer::Pencil);
        assert_eq!(h.undo_line(), Some(LineLayer::Pencil));
        assert_eq!(h.line_redo_count(), 1);
        h.wet_stroke_finished();
        assert!(h.redo_line().is_none());
    }

    #[test]
    fn wet_filled_follows_what_is_on_the_wet_layer() {
        let mut h = History::default();
        assert!(!h.wet_filled());
        h.wet_stroke_finished();
        assert!(h.wet_filled());
        h.wet_undone();
        assert!(!h.wet_filled(), "最初の一筆を戻すと空に戻る");
        h.wet_stroke_finished();
        h.wet_layer_cleared();
        assert!(!h.wet_filled());
        h.wet_undone();
        assert!(h.wet_filled());
        h.wet_dried();
        assert!(h.wet_filled(), "にじみを止めても色は残る");
        h.wet_baked();
        assert!(!h.wet_filled());
        h.wet_rewetted();
        assert!(h.wet_filled());
    }

    #[test]
    fn line_undo_and_redo_keep_order() {
        let mut h = History::default();
        draw(&mut h, LineLayer::Pen);
        h.line_cleared(LineLayer::Pen);
        assert_eq!(h.undo_line(), Some(LineLayer::Pen));
        assert_eq!(h.next_undo(), Some(UndoKind::Line));
        let redone = h.redo_line().unwrap();
        assert!(redone.op == lineart::LineOp::Clear);
        assert_eq!(h.order, [UndoKind::Line, UndoKind::Line]);
    }
}
