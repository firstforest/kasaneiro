use crate::{Event, Studio};
use gpu::GpuCanvas;
use history::UndoKind;
use lineart::{LineLayer, LineOp, LineSegment, stroke_splats};
use usage::{Refusal, Undone};

impl Studio {
    pub fn can_undo(&self) -> bool {
        !self.painting
            && (self.lasso.is_some()
                || self.history.can_undo()
                || self
                    .selection
                    .as_ref()
                    .is_some_and(lineart::Selection::changed))
    }

    pub fn can_redo(&self) -> bool {
        !self.painting && self.history.can_redo()
    }

    pub fn undo(&mut self) {
        self.unless_painting(Self::undo_last);
    }

    pub fn redo(&mut self) {
        self.unless_painting(|studio| {
            studio.confirm_selection();
            studio.redo_line();
        });
    }

    fn undo_last(&mut self) {
        if self.lasso.take().is_some() {
            return;
        }
        if self.cancel_selection() {
            self.events.push(Event::Undone(Undone::Selection));
            return;
        }
        match self.history.next_undo() {
            Some(UndoKind::Wet) => {
                self.stop_fast_forward();
                self.change_picture(|c| {
                    c.restore_wet();
                    Ok(())
                });
                self.history.wet_undone();
                self.events.push(Event::Undone(Undone::Wet));
            }
            Some(UndoKind::Line) => {
                self.undo_line();
                self.events.push(Event::Undone(Undone::Line));
            }
            None => self.report_refusal(Refusal::NothingToUndo),
        }
    }

    fn undo_line(&mut self) {
        let Some(target) = self.history.undo_line() else {
            return;
        };
        let base = self.history.redraw_base(target);
        let remaining: Vec<(LineOp, Vec<LineSegment>)> = self
            .history
            .live_strokes(target)
            .map(|s| (s.op, stroke_splats(s)))
            .collect();
        self.change_picture(|c| {
            match &base {
                Some(lines) => c.write_line(target, lines)?,
                None => c.clear_line(target),
            }
            remaining
                .iter()
                .try_for_each(|(op, segments)| draw_line_op(c, target, op, segments))
        });
    }

    fn redo_line(&mut self) {
        let Some(stroke) = self.history.redo_line().cloned() else {
            return;
        };
        let segments = stroke_splats(&stroke);
        self.change_picture(|c| draw_line_op(c, stroke.target, &stroke.op, &segments));
    }
}

fn draw_line_op(
    canvas: &mut GpuCanvas,
    target: LineLayer,
    op: &LineOp,
    segments: &[LineSegment],
) -> Result<(), String> {
    match op {
        LineOp::Stroke => canvas.redraw_stroke(target, segments),
        LineOp::Transform(transform) => canvas.transform_line(target, transform),
        LineOp::Clear => {
            canvas.clear_line(target);
            Ok(())
        }
    }
}
