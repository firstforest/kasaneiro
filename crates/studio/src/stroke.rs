//! ストロークの始め・途中・終わりに、履歴と合図へ伝えること。splat への変換は呼び出し側が行う。

use crate::Studio;
use lineart::LineLayer;

impl Studio {
    pub fn begin_stroke(&mut self, pos: [f32; 2], pressure: f32) {
        self.painting = true;
        self.document.stroke_started();
        self.carry_brush_from_mixpad();
        self.refill_brush();
        self.cues.tone(&self.brush, &self.palette);
        self.cues.press(self.tools.tool(), pos, pressure);
        let Some(target) = self.tools.line_target() else {
            self.canvas.read().unwrap().backup_wet();
            return;
        };
        self.show_line_layer(target);
        self.history.line_stroke_started(target, self.params);
        if target == LineLayer::Pen {
            self.canvas.read().unwrap().snapshot_pen_base();
        }
    }

    pub fn move_stroke(&mut self, pos: [f32; 2], pressure: f32) {
        self.cues.moved(pos, pressure);
        if self.tools.line_target().is_some() {
            self.history.push_line_point(pos, pressure, &self.params);
        }
    }

    pub fn end_stroke(&mut self) {
        self.painting = false;
        self.cues.release();
        if self.tools.line_target().is_some() {
            self.history.line_stroke_finished(&self.params);
        } else {
            self.history.wet_stroke_finished();
        }
    }

    pub fn abort_stroke(&mut self) {
        self.painting = false;
    }

    pub fn begin_mixpad_stroke(&mut self) {
        self.refill_brush();
    }

    pub fn replay_painted(&mut self) {
        self.history.wet_painted_elsewhere();
    }

    /// 隠したまま描くと、見えない線が残ることになる
    pub(crate) fn show_line_layer(&mut self, target: LineLayer) {
        match target {
            LineLayer::Pencil => self.params.show_pencil = 1,
            LineLayer::Pen => self.params.show_pen = 1,
            LineLayer::Highlight => self.params.show_highlight = 1,
        }
    }
}
