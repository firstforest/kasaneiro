use crate::filter::{Lowpass, Smooth};
use std::f32::consts::TAU;

/// 左右でこの比だけずらし、うなりと広がりを出す(約 5 セント)
const DETUNE: f32 = 1.0029;
const BASS_GAIN: f32 = 0.32;
const UPPER_GAIN: f32 = 0.09;

struct Osc {
    hz: Smooth,
    phase: [f32; 2],
}

/// 鳴り続ける和音。いちばん下は正弦波、上の3つはのこぎり波
pub struct Bed {
    sample_rate: f32,
    oscs: [Osc; 4],
    /// 最初の和音は滑らせずに始める
    started: bool,
    gain: Smooth,
    cutoff: Smooth,
    filter: [Lowpass; 2],
}

impl Bed {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            oscs: std::array::from_fn(|i| Osc {
                hz: Smooth::new(0.0, 0.12, sample_rate),
                // 位相をそろえると出だしで山が重なる
                phase: [i as f32 * 0.23, i as f32 * 0.23 + 0.5].map(f32::fract),
            }),
            started: false,
            gain: Smooth::new(0.0, 0.8, sample_rate),
            cutoff: Smooth::new(300.0, 1.2, sample_rate),
            filter: [Lowpass::default(); 2],
        }
    }

    pub fn set(&mut self, chord: [f32; 4], gain: f32, cutoff: f32) {
        for (osc, hz) in self.oscs.iter_mut().zip(chord) {
            if self.started {
                osc.hz.target = hz;
            } else {
                osc.hz.jump(hz);
            }
        }
        self.started = true;
        self.gain.target = gain;
        self.cutoff.target = cutoff;
    }

    pub fn sample(&mut self) -> [f32; 2] {
        let gain = self.gain.step();
        let cutoff = self.cutoff.step();
        let mut out = [0.0; 2];
        for (i, osc) in self.oscs.iter_mut().enumerate() {
            let step = osc.hz.step() / self.sample_rate;
            for (c, step) in [step / DETUNE, step * DETUNE].into_iter().enumerate() {
                let phase = &mut osc.phase[c];
                *phase = (*phase + step).fract();
                out[c] += if i == 0 {
                    (*phase * TAU).sin() * BASS_GAIN
                } else {
                    saw(*phase, step) * UPPER_GAIN
                };
            }
        }
        std::array::from_fn(|c| self.filter[c].sample(out[c], cutoff, self.sample_rate) * gain)
    }
}

/// 折り返し雑音を抑えたのこぎり波(PolyBLEP)
fn saw(phase: f32, step: f32) -> f32 {
    let naive = 2.0 * phase - 1.0;
    let fix = if phase < step {
        let t = phase / step;
        2.0 * t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    };
    naive - fix
}
