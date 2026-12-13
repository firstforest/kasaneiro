//! 元に戻す / やり直すの履歴。水彩と線画を1本の操作順で持ち、Ctrl+Z を最後の操作の種類で振り分ける。
//!
//! - 線画: 操作そのもの([`LineHistory`])を多段で持ち、Undo は引き直し、Redo もできる
//! - 水彩: 退避は GPU テクスチャ1組だけなので**最新の1件だけ**戻せ、Redo はない。新しい水彩の操作で
//!   退避が上書きされると古い水彩の印は無効になり、線画の Redo も捨てる(順序が破綻しないように)

use lineart::{LineHistory, LineLayer, LineTransform, RasterStroke};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UndoKind {
    Line,
    Wet,
}

#[derive(Default)]
pub struct History {
    pub lines: LineHistory,
    /// 古い順
    order: Vec<UndoKind>,
    /// 「このレイヤーをクリア」で水彩を空にしてから、水彩に何も載っていない間 true。続けてクリアすると
    /// 空の状態で1段の退避を上書きし、元に戻すで消した絵が戻らなくなるので、この間は水彩のクリアを許さない
    wet_cleared: bool,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.order.is_empty()
    }

    /// 次の Undo で戻る操作の種類
    pub fn next_undo(&self) -> Option<UndoKind> {
        self.order.last().copied()
    }

    pub fn can_clear_wet(&self) -> bool {
        !self.wet_cleared
    }

    /// キャンバスを作り直す・全部消す
    pub fn clear(&mut self) {
        self.lines.clear();
        self.order.clear();
        self.wet_cleared = false;
    }

    /// 作品を読み込んだ: 履歴を捨て、いまの線画([鉛筆, ペン, ハイライト])を引き直しの起点にする
    pub fn reset_with_base(&mut self, lines: [Vec<f32>; 3]) {
        self.clear();
        self.lines.reset_with_base(lines);
    }

    /// 水彩のストロークを描き終えた(描き始めに退避を取ってある)
    pub fn wet_stroke_finished(&mut self) {
        self.push_wet();
        self.wet_cleared = false;
    }

    /// 水彩レイヤーを空にした(空にする前に退避を取ってある)
    pub fn wet_layer_cleared(&mut self) {
        self.push_wet();
        self.wet_cleared = true;
    }

    /// 乾かす・にじみを止める: 水彩を退避と別の経路で書き替えたので、水彩の Undo はできなくなる
    pub fn wet_dried(&mut self) {
        self.order.retain(|k| *k != UndoKind::Wet);
    }

    /// 全体を濡らした: 水彩の Undo はできなくなり、水彩はもう空ではない
    pub fn wet_rewetted(&mut self) {
        self.wet_dried();
        self.wet_cleared = false;
    }

    /// 描き終えた線画のストロークを積む。点が1つもなければ積まずに false
    pub fn line_stroke_finished(&mut self) -> bool {
        let pushed = self.lines.finish();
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
        self.wet_cleared = false;
        self.remove_last(UndoKind::Wet);
    }

    /// 最後の線画の操作を Redo へ移す。引き直す線画レイヤーを返す
    /// (起点は `lines.redraw_base`、操作は `lines.live_strokes`)
    pub fn undo_line(&mut self) -> Option<LineLayer> {
        let stroke = self.lines.done.pop()?;
        let target = stroke.target;
        self.lines.redo.push(stroke);
        self.remove_last(UndoKind::Line);
        Some(target)
    }

    /// Redo の先頭を履歴へ戻す。適用し直す操作を返す
    pub fn redo_line(&mut self) -> Option<&RasterStroke> {
        let stroke = self.lines.redo.pop()?;
        self.lines.done.push(stroke);
        self.order.push(UndoKind::Line);
        self.lines.done.last()
    }

    fn push_wet(&mut self) {
        self.order.retain(|k| *k != UndoKind::Wet);
        self.order.push(UndoKind::Wet);
        self.lines.redo.clear();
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
    use params::SimParams;

    fn draw(h: &mut History, target: LineLayer) {
        h.lines.begin(target, SimParams::default());
        h.lines.push_point([1.0, 2.0], 1.0);
        assert!(h.line_stroke_finished());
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
        assert_eq!(h.lines.redo.len(), 1);
        h.wet_stroke_finished();
        assert!(h.redo_line().is_none());
    }

    #[test]
    fn clearing_wet_twice_is_refused_until_something_is_painted() {
        let mut h = History::default();
        assert!(h.can_clear_wet());
        h.wet_layer_cleared();
        assert!(!h.can_clear_wet());
        h.wet_dried();
        assert!(!h.can_clear_wet());
        h.wet_rewetted();
        assert!(h.can_clear_wet());
        h.wet_layer_cleared();
        h.wet_undone();
        assert!(h.can_clear_wet());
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
