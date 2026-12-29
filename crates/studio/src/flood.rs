use crate::Studio;
use ::tool::Tool;
use geom::Vec2;
use lasso::Lasso;

impl Studio {
    pub fn lasso(&self) -> Option<&Lasso> {
        self.lasso.as_ref()
    }

    pub fn start_lasso(&mut self, at: Vec2) {
        self.lasso = Some(Lasso::start(at));
    }

    pub fn extend_lasso(&mut self, to: Vec2) {
        if let Some(lasso) = &mut self.lasso {
            lasso.extend(to);
        }
    }

    pub fn cancel_lasso(&mut self) {
        self.lasso = None;
    }

    pub fn flood_lasso(&mut self, min_width: f32) {
        let Some(lasso) = self.lasso.take() else {
            return;
        };
        if lasso.is_thinner_than(min_width) {
            return;
        }
        self.stop_fast_forward();
        let outline: Vec<[f32; 2]> = lasso.outline().iter().map(|p| p.to_array()).collect();
        let water = self.params.water_at_wetness(self.params.flood_level);
        if self.change_picture(|c| {
            c.backup_wet();
            c.flood(&outline, water)
        }) {
            log::info!("水張り");
            self.document.stroke_started();
            self.history.wet_stroke_finished();
        }
    }

    pub(crate) fn drop_lasso_left_behind(&mut self) {
        if self.tools.tool() != Tool::Flood {
            self.lasso = None;
        }
    }
}
