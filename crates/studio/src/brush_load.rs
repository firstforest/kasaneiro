//! 正典は GPU の筆バッファで、[`Studio::brush`] はその写し(描いている間は数フレーム遅れる)

use crate::Studio;
use ::brush::load::BrushLoad;
use ::tool::WetTool;

impl Studio {
    pub fn brush(&self) -> BrushLoad {
        self.brush
    }

    pub fn brush_for_next_stroke(&self) -> BrushLoad {
        if self.auto_refill {
            self.brush_refill
        } else {
            self.brush
        }
    }

    pub fn brush_refill(&self) -> BrushLoad {
        self.brush_refill
    }

    pub fn auto_refill(&self) -> bool {
        self.auto_refill
    }

    pub fn set_auto_refill(&mut self, on: bool) {
        self.auto_refill = on;
    }

    pub fn pull_brush(&mut self) {
        self.brush = self.canvas.read().unwrap().brush_mirror();
    }

    pub fn sync_brush(&mut self) -> BrushLoad {
        let synced = self.canvas.write().unwrap().sync_brush();
        match synced {
            Ok(load) => self.brush = load,
            Err(e) => self.report_failure(e),
        }
        self.brush
    }

    pub fn set_brush(&mut self, load: BrushLoad) {
        self.brush = load;
        self.canvas.write().unwrap().set_brush(load);
    }

    pub fn prepare_brush(&mut self, edit: impl FnOnce(&mut BrushLoad)) {
        let mut load = if self.auto_refill && !self.painting {
            self.brush_refill
        } else {
            self.sync_brush()
        };
        edit(&mut load);
        self.set_brush(load);
        self.edit_tools(|t| t.select_wet(WetTool::Paint));
        self.brush_refill = self.brush;
    }

    pub(crate) fn refill_brush(&mut self) {
        if self.auto_refill {
            self.set_brush(self.brush_refill);
        }
    }

    /// 制作過程の記録に残るよう、本体のキャンバスへ書き直す
    pub(crate) fn carry_brush_from_mixpad(&mut self) {
        if std::mem::take(&mut self.mixpad_changed_brush) && crate::JOURNALING && !self.auto_refill
        {
            let load = self.sync_brush();
            self.set_brush(load);
        }
    }
}
