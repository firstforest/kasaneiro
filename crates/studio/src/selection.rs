//! 線画の範囲選択。動かしている間のプレビューは、`GpuCanvas` に取った元の絵から作り直す。

use crate::Studio;
use geom::{Rect, Vec2};
use lineart::LineLayer;
use lineart::select::{Grab, Selection};

impl Studio {
    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// `grab` が None なら、前の選択を確定して `at` から範囲を引き始める
    pub fn press_selection(&mut self, target: LineLayer, grab: Option<Grab>, at: Vec2) {
        match (grab, &mut self.selection) {
            (Some(grab), Some(selection)) => selection.grab(grab, at),
            _ => {
                self.confirm_selection();
                self.show_line_layer(target);
                let start = self.canvas_bounds().clamp(at);
                self.selection = Some(Selection::start(target, start));
            }
        }
    }

    pub fn drag_selection(&mut self, to: Vec2, snap_angle: bool) {
        let bounds = self.canvas_bounds();
        if let Some(selection) = &mut self.selection {
            selection.drag_to(to, bounds, snap_angle);
        }
    }

    /// 引いた範囲の短い辺が `min_side` より小さければ、選択にしない
    pub fn release_selection(&mut self, min_side: f32) {
        if let Some(selection) = &mut self.selection {
            let just_drawn = selection.release();
            if just_drawn && selection.src().size().min_elem() < min_side {
                self.selection = None;
            }
        }
    }

    pub fn preview_selection(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let Some((transform, first)) = selection.pending_preview() else {
            return;
        };
        let target = selection.layer();
        let previewed = self.change_picture(|c| {
            if first {
                c.snapshot_line_base(target);
            }
            c.apply_line_transform(target, &transform)
        });
        if previewed && let Some(selection) = &mut self.selection {
            selection.mark_applied();
        }
    }

    pub fn confirm_selection(&mut self) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        if selection.is_applied() && selection.changed() {
            self.history
                .line_transformed(selection.layer(), selection.transform());
            self.report_status("選んだ範囲を変形しました");
        }
    }

    /// 動かした分を元の絵へ戻したら true
    pub fn cancel_selection(&mut self) -> bool {
        let Some(selection) = self.selection.take() else {
            return false;
        };
        if !selection.is_applied() {
            return false;
        }
        self.change_picture(|c| {
            c.restore_line_base(selection.layer());
            Ok(())
        });
        selection.changed()
    }

    pub(crate) fn confirm_selection_left_behind(&mut self) {
        if let Some(selection) = &self.selection
            && self.tools.select_target() != Some(selection.layer())
        {
            self.confirm_selection();
        }
    }

    fn canvas_bounds(&self) -> Rect {
        let size = geom::vec2(self.spec.width as f32, self.spec.height as f32);
        Rect::from_min_size(Vec2::ZERO, size)
    }
}
