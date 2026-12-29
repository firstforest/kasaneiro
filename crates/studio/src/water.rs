use crate::Studio;
use clock::rush::Rush;
use clock::water_level::WaterLevel;
use gpu::Readback;
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct WaterWatch {
    shown: bool,
    fast_forward_to: Option<WaterLevel>,
    highest_wetness: Option<f32>,
    rush: Rush,
    readings: VecDeque<Readback<f32>>,
    unmeasured_steps: u32,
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

    /// 水位まで早送りしている間だけ Some
    pub fn rush_ticks(&mut self, steps_per_tick: u32, now_secs: f64) -> Option<u32> {
        let level = self.water.fast_forward_to?;
        let evaporation = self.params.evaporation_per_step();
        Some(
            self.water
                .rush
                .next_ticks(level, evaporation, steps_per_tick, now_secs),
        )
    }

    pub(crate) fn watch_water(&mut self, steps: u32) {
        self.receive_water();
        if !self.water.measures() {
            self.water = WaterWatch::default();
            return;
        }
        self.water.unmeasured_steps += steps;
        let nothing_new = self.water.unmeasured_steps == 0 && !self.water.readings.is_empty();
        if nothing_new || !self.water.rush.has_room() {
            return;
        }
        let reading = self.canvas.read().unwrap().begin_read_water_peak();
        match reading {
            Ok(reading) => {
                self.water.readings.push_back(reading);
                let steps = std::mem::take(&mut self.water.unmeasured_steps);
                self.water.rush.sent(steps);
            }
            Err(e) => self.water_unreadable(e),
        }
    }

    fn receive_water(&mut self) {
        while let Some(measured) = self.water.readings.front_mut().and_then(Readback::poll) {
            self.water.readings.pop_front();
            match measured {
                Ok(water) => self.water_measured(self.params.paper_wetness(water)),
                Err(e) => {
                    self.water.readings.clear();
                    self.water.rush = Rush::default();
                    return self.water_unreadable(e);
                }
            }
        }
    }

    fn water_measured(&mut self, highest: f32) {
        self.water.rush.measured(highest);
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
