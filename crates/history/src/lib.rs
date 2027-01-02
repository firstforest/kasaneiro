//! 水彩の退避は GPU テクスチャ1組だけなので、戻せるのは最新の1件だけで Redo もない。
//! 退避が上書きされたら、順序が破綻しないよう古い水彩の印と線画の Redo を捨てる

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
    order: Vec<UndoKind>,
    /// 空のまま続けてクリアすると、空の状態で1段の退避を上書きして、消した絵が戻らなくなる
    wet_filled: bool,
    wet_filled_before: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.order.is_empty()
    }

    pub fn next_undo(&self) -> Option<UndoKind> {
        self.order.last().copied()
    }

    pub fn can_undo_wet(&self) -> bool {
        self.order.contains(&UndoKind::Wet)
    }

    pub fn wet_filled(&self) -> bool {
        self.wet_filled
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.order.clear();
        self.wet_filled = false;
    }

    pub fn reset_with_base(&mut self, lines: [Vec<f32>; 3]) {
        self.clear();
        self.lines.reset_with_base(lines);
        self.wet_filled = true;
    }

    pub fn wet_stroke_finished(&mut self) {
        self.push_wet();
        self.wet_filled_before = self.wet_filled;
        self.wet_filled = true;
    }

    pub fn wet_layer_cleared(&mut self) {
        self.push_wet();
        self.wet_filled_before = self.wet_filled;
        self.wet_filled = false;
    }

    pub fn wet_baked(&mut self) {
        self.wet_dried();
        self.wet_filled = false;
    }

    pub fn wet_painted_elsewhere(&mut self) {
        self.wet_filled = true;
    }

    pub fn wet_dried(&mut self) {
        self.forget_wet();
    }

    pub fn wet_backup_lost(&mut self) {
        self.forget_wet();
    }

    pub fn wet_rewetted(&mut self) {
        self.wet_dried();
        self.wet_filled = true;
    }

    pub fn line_stroke_started(&mut self, target: LineLayer, params: SimParams) {
        self.lines.begin(target, params);
    }

    pub fn push_line_point(&mut self, pos: [f32; 2], pressure: f32, params: &SimParams) {
        self.lines.push_point(pos, pressure, params);
    }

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

    pub fn wet_undone(&mut self) {
        self.wet_filled = self.wet_filled_before;
        self.remove_last(UndoKind::Wet);
    }

    pub fn undo_line(&mut self) -> Option<LineLayer> {
        let target = self.lines.undo()?;
        self.remove_last(UndoKind::Line);
        Some(target)
    }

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

    pub fn redraw_base(&self, target: LineLayer) -> Option<Arc<Vec<f32>>> {
        self.lines.redraw_base(target)
    }

    pub fn live_strokes(&self, target: LineLayer) -> impl Iterator<Item = &RasterStroke> {
        self.lines.live_strokes(target)
    }

    fn forget_wet(&mut self) {
        self.order.retain(|k| *k != UndoKind::Wet);
    }

    fn push_wet(&mut self) {
        self.forget_wet();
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
