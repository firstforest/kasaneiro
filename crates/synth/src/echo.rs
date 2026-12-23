use crate::filter::Smooth;
use std::f32::consts::TAU;

/// いちばん遅い拍(20 BPM の付点4分音符)が入る長さ
const MAX_SECS: f32 = 4.6;
const LOW_CUT_HZ: f32 = 250.0;
const HIGH_CUT_HZ: f32 = 2500.0;

/// 返るたびに左右が入れ替わり、こもっていくこだま
pub(crate) struct Echo {
    sample_rate: f32,
    buffer: Vec<[f32; 2]>,
    pos: usize,
    delay: Smooth,
    started: bool,
    send: Smooth,
    feedback: f32,
    low: [Smooth; 2],
    high: [Smooth; 2],
}

impl Echo {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let filter = |hz: f32| [Smooth::new(0.0, 1.0 / (TAU * hz), sample_rate); 2];
        Self {
            sample_rate,
            buffer: vec![[0.0; 2]; (MAX_SECS * sample_rate) as usize + 2],
            pos: 0,
            delay: Smooth::new(1.0, 0.3, sample_rate),
            started: false,
            send: Smooth::new(0.0, 0.3, sample_rate),
            feedback: 0.0,
            low: filter(LOW_CUT_HZ),
            high: filter(HIGH_CUT_HZ),
        }
    }

    pub(crate) fn set(&mut self, secs: f32, send: f32, feedback: f32) {
        let delay = (secs * self.sample_rate).clamp(1.0, (self.buffer.len() - 2) as f32);
        if self.started {
            self.delay.aim(delay);
        } else {
            self.delay.jump(delay);
        }
        self.started = true;
        self.send.aim(send);
        self.feedback = feedback;
    }

    pub(crate) fn sample(&mut self, x: [f32; 2]) -> [f32; 2] {
        let len = self.buffer.len();
        let delay = self.delay.step();
        let whole = delay as usize;
        let part = delay - whole as f32;
        let near = self.buffer[(self.pos + len - whole) % len];
        let far = self.buffer[(self.pos + len - whole - 1) % len];
        let send = self.send.step();
        let out: [f32; 2] = std::array::from_fn(|c| {
            self.high[c].aim(near[c] + (far[c] - near[c]) * part);
            let y = self.high[c].step();
            self.low[c].aim(y);
            let y = y - self.low[c].step();
            if y.abs() < 1e-15 { 0.0 } else { y }
        });
        self.buffer[self.pos] =
            std::array::from_fn(|c| x[1 - c] * send + out[1 - c] * self.feedback);
        self.pos = (self.pos + 1) % len;
        out
    }
}
