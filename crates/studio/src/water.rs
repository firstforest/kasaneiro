use crate::Studio;
use clock::water_level::WaterLevel;
use gpu::Readback;

#[derive(Default)]
pub(crate) struct WaterWatch {
    shown: bool,
    fast_forward_to: Option<WaterLevel>,
    highest_wetness: Option<f32>,
    reading: Option<Readback<f32>>,
}

impl WaterWatch {
    fn measures(&self) -> bool {
        self.shown || self.fast_forward_to.is_some()
    }
}

impl Studio {
    pub fn show_water(&mut self, shown: bool) {
        self.water.shown = shown;
    }

    pub fn shows_water(&self) -> bool {
        self.water.shown
    }

    pub fn fast_forward_to(&self) -> Option<WaterLevel> {
        self.water.fast_forward_to
    }

    /// 満タンを 1 とする。測っている間だけ Some
    pub fn highest_wetness(&self) -> Option<f32> {
        self.water.highest_wetness
    }

    pub fn start_fast_forward_to(&mut self, level: WaterLevel) {
        self.unless_painting(|studio| {
            log::info!("水位 {}% まで早送り: 開始", level.percent());
            studio.water = WaterWatch {
                shown: studio.water.shown,
                fast_forward_to: Some(level),
                ..WaterWatch::default()
            };
        });
    }

    pub fn change_fast_forward_level(&mut self, level: WaterLevel) {
        if let Some(running) = &mut self.water.fast_forward_to {
            *running = level;
        }
    }

    pub fn stop_fast_forward(&mut self) {
        if self.water.fast_forward_to.take().is_some() {
            log::info!("水位まで早送り: 中止");
        }
    }

    pub(crate) fn watch_water(&mut self) {
        if !self.water.measures() {
            self.water.highest_wetness = None;
            self.water.reading = None;
            return;
        }
        if let Some(measured) = self.water.reading.as_mut().and_then(Readback::poll) {
            self.water.reading = None;
            match measured {
                Ok(water) => self.water_measured(self.params.paper_wetness(water)),
                Err(e) => return self.water_unreadable(e),
            }
        }
        if self.water.reading.is_none() && self.water.measures() {
            let reading = self.canvas.read().unwrap().begin_read_water_peak();
            match reading {
                Ok(reading) => self.water.reading = Some(reading),
                Err(e) => self.water_unreadable(e),
            }
        }
    }

    fn water_measured(&mut self, highest: f32) {
        let first = self.water.highest_wetness.replace(highest).is_none();
        let Some(level) = self
            .water
            .fast_forward_to
            .filter(|level| level.reached_by(highest))
        else {
            return;
        };
        log::info!("水位 {}% まで早送り: 完了", level.percent());
        self.water.fast_forward_to = None;
        if first {
            self.report_status(format!("水位はもう {}% 以下です", level.percent()));
        }
    }

    fn water_unreadable(&mut self, error: String) {
        if self.water.fast_forward_to.take().is_some() {
            self.report_failure(error);
        }
    }
}
