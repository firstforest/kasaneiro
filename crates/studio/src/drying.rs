use crate::{Event, Studio};
use cue::DryAction;
use usage::Refusal;

impl Studio {
    pub fn dry(&mut self, action: DryAction) {
        self.unless_painting(|studio| match action {
            DryAction::Bake => studio.bake(),
            DryAction::Stop => studio.stop_bleeding(),
            DryAction::Rewet => studio.rewet(),
        });
    }

    /// 水彩が空のまま乾かすと、空の層が層の枠を使ってしまう
    fn bake(&mut self) {
        if !self.history.wet_filled() {
            self.report_refusal(Refusal::EmptyWet);
            return;
        }
        log::info!("乾かす(固定)");
        let palette = self.palette.clone();
        if self.change_picture(|c| c.bake_dry(&palette)) {
            self.history.wet_baked();
            self.dried(DryAction::Bake);
        }
    }

    fn stop_bleeding(&mut self) {
        log::info!("にじみを止める");
        if self.change_picture(gpu::GpuCanvas::fast_dry) {
            self.history.wet_dried();
            self.dried(DryAction::Stop);
        }
    }

    fn rewet(&mut self) {
        log::info!("全体を濡らす");
        self.stop_fast_forward();
        if self.change_picture(gpu::GpuCanvas::rewet) {
            self.history.wet_rewetted();
            self.dried(DryAction::Rewet);
        }
    }

    fn dried(&mut self, action: DryAction) {
        self.cues.dry(action);
        self.events.push(Event::Dried(action));
    }
}
