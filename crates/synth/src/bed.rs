use crate::filter::{Filter, Smooth};
use std::f32::consts::{FRAC_PI_2, TAU};

/// 1つの音を重ねる4本の音程のずれ。左右で向きを変えて広げる
const DETUNE: [f32; 4] = [-0.0048, -0.0016, 0.0016, 0.0048];
const GAIN: f32 = 0.031;
/// 和音が入れ替わる長さ(秒)
const FADE_SECS: f32 = 0.9;
/// こもり具合をゆっくり揺らす速さと深さ
const SWAY_HZ: f32 = 0.11;
const SWAY: f32 = 0.3;

/// 和音1つぶんの、のこぎり波の重なり
struct Pad {
    hz: [f32; 4],
    phase: [[[f32; 4]; 2]; 4],
}

impl Pad {
    fn new(seed: f32) -> Self {
        Self {
            hz: [0.0; 4],
            // 位相をそろえると出だしで山が重なる
            phase: std::array::from_fn(|n| {
                std::array::from_fn(|c| {
                    std::array::from_fn(|d| ((n * 8 + c * 4 + d) as f32 * 0.618 + seed).fract())
                })
            }),
        }
    }

    fn sample(&mut self, sample_rate: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for (hz, sides) in self.hz.iter().zip(&mut self.phase) {
            for ((out, phases), side) in out.iter_mut().zip(sides).zip([1.0, -0.9]) {
                for (phase, detune) in phases.iter_mut().zip(DETUNE) {
                    let step = hz * (1.0 + detune * side) / sample_rate;
                    *phase = (*phase + step).fract();
                    *out += saw(*phase, step);
                }
            }
        }
        out.map(|x| x * GAIN)
    }
}

/// 鳴り続ける和音
pub(crate) struct Bed {
    sample_rate: f32,
    /// [鳴っている和音, 次の和音]
    pads: [Pad; 2],
    /// 次の和音へ移った割合。移っていなければ None
    fade: Option<f32>,
    /// 移っている間に届いた和音
    waiting: Option<[f32; 4]>,
    started: bool,
    gain: Smooth,
    cutoff: Smooth,
    sway: f32,
    filters: [[Filter; 2]; 2],
}

impl Bed {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            pads: [Pad::new(0.0), Pad::new(0.37)],
            fade: None,
            waiting: None,
            started: false,
            gain: Smooth::new(0.0, 1.2, sample_rate),
            cutoff: Smooth::new(300.0, 1.2, sample_rate),
            sway: 0.0,
            filters: [[Filter::default(); 2]; 2],
        }
    }

    pub(crate) fn set(&mut self, chord: [f32; 4], gain: f32, cutoff: f32) {
        if self.started {
            self.waiting = Some(chord);
        } else {
            self.pads[0].hz = chord;
            self.started = true;
        }
        self.gain.aim(gain);
        self.cutoff.aim(cutoff);
    }

    pub(crate) fn sample(&mut self) -> [f32; 2] {
        if self.fade.is_none()
            && let Some(chord) = self.waiting.take()
            && chord != self.pads[0].hz
        {
            self.pads[1].hz = chord;
            self.fade = Some(0.0);
        }
        let mut out = self.pads[0].sample(self.sample_rate);
        if let Some(fade) = &mut self.fade {
            let next = self.pads[1].sample(self.sample_rate);
            let (rise, fall) = (*fade * FRAC_PI_2).sin_cos();
            out = std::array::from_fn(|c| out[c] * fall + next[c] * rise);
            *fade += 1.0 / (FADE_SECS * self.sample_rate);
            if *fade >= 1.0 {
                self.pads.swap(0, 1);
                self.fade = None;
            }
        }
        self.sway = (self.sway + SWAY_HZ / self.sample_rate).fract();
        let cutoff = self.cutoff.step() * (1.0 + SWAY * (self.sway * TAU).sin());
        let gain = self.gain.step();
        std::array::from_fn(|c| {
            let [first, second] = &mut self.filters[c];
            let x = first.run(out[c], cutoff, 0.9, self.sample_rate).low;
            second.run(x, cutoff * 1.6, 0.6, self.sample_rate).low * gain
        })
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
