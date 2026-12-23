use crate::filter::{Lowpass, Smooth};
use std::f32::consts::{FRAC_PI_2, TAU};

/// 1つの音を重ねる3本の音程の比(0、+3、-3 セント)
const DETUNE: [f32; 3] = [1.0, 1.001_734, 0.998_269];
const BASS_GAIN: f32 = 0.13;
/// 小さなスピーカーでも低音の高さが分かるように足す倍音
const BASS_OVERTONE: f32 = 0.45;
const UPPER_GAIN: f32 = 0.075;
/// 和音が入れ替わる長さ(秒)
const FADE_SECS: f32 = 1.1;

/// 和音1つぶんの、のこぎり波の重なり。左右で位相を変えて広げる
struct Pad {
    hz: [f32; 3],
    phase: [[[f32; 3]; 2]; 3],
}

impl Pad {
    fn new(seed: f32) -> Self {
        Self {
            hz: [0.0; 3],
            // 位相をそろえると出だしで山が重なる
            phase: std::array::from_fn(|n| {
                std::array::from_fn(|c| {
                    std::array::from_fn(|d| ((n * 6 + c * 3 + d) as f32 * 0.618 + seed).fract())
                })
            }),
        }
    }

    fn sample(&mut self, per_hz: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for (hz, sides) in self.hz.iter().zip(&mut self.phase) {
            for (out, phases) in out.iter_mut().zip(sides) {
                for (phase, detune) in phases.iter_mut().zip(DETUNE) {
                    let step = hz * detune * per_hz;
                    *phase = (*phase + step).fract();
                    *out += saw(*phase, step);
                }
            }
        }
        out.map(|x| x * UPPER_GAIN)
    }
}

/// 鳴り続ける和音。いちばん下は中央の正弦波、上はのこぎり波
pub(crate) struct Bed {
    sample_rate: f32,
    bass_hz: Smooth,
    bass_phase: f32,
    fifth: Smooth,
    /// [鳴っている和音, 次の和音]
    pads: [Pad; 2],
    /// 次の和音へ移った割合。移っていなければ None
    fade: Option<f32>,
    /// 移っている間に届いた和音
    waiting: Option<[f32; 3]>,
    started: bool,
    gain: Smooth,
    cutoff: Smooth,
    filter: [Lowpass; 2],
}

impl Bed {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            bass_hz: Smooth::new(0.0, 0.3, sample_rate),
            bass_phase: 0.0,
            fifth: Smooth::new(0.0, 2.0, sample_rate),
            pads: [Pad::new(0.0), Pad::new(0.37)],
            fade: None,
            waiting: None,
            started: false,
            gain: Smooth::new(0.0, 1.2, sample_rate),
            cutoff: Smooth::new(300.0, 1.2, sample_rate),
            filter: [Lowpass::default(); 2],
        }
    }

    pub(crate) fn set(&mut self, bass: f32, fifth: f32, chord: [f32; 3], gain: f32, cutoff: f32) {
        if self.started {
            self.bass_hz.aim(bass);
            self.waiting = Some(chord);
        } else {
            self.bass_hz.jump(bass);
            self.pads[0].hz = chord;
            self.started = true;
        }
        self.fifth.aim(fifth);
        self.gain.aim(gain);
        self.cutoff.aim(cutoff);
    }

    pub(crate) fn sample(&mut self, wow: f32) -> [f32; 2] {
        if self.fade.is_none()
            && let Some(chord) = self.waiting.take()
            && chord != self.pads[0].hz
        {
            self.pads[1].hz = chord;
            self.fade = Some(0.0);
        }
        let per_hz = wow / self.sample_rate;
        let mut out = self.pads[0].sample(per_hz);
        if let Some(fade) = &mut self.fade {
            let next = self.pads[1].sample(per_hz);
            let (rise, fall) = (*fade * FRAC_PI_2).sin_cos();
            out = std::array::from_fn(|c| out[c] * fall + next[c] * rise);
            *fade += 1.0 / (FADE_SECS * self.sample_rate);
            if *fade >= 1.0 {
                self.pads.swap(0, 1);
                self.fade = None;
            }
        }
        // うなりのない(3:2 の)5度を同じ位相から作るため、2周期で一巡させる
        self.bass_phase = (self.bass_phase + self.bass_hz.step() * per_hz * 0.5).fract();
        let angle = self.bass_phase * TAU;
        let bass = ((angle * 2.0).sin()
            + (angle * 3.0).sin() * self.fifth.step()
            + (angle * 4.0).sin() * BASS_OVERTONE)
            * BASS_GAIN;
        let gain = self.gain.step();
        let cutoff = self.cutoff.step();
        std::array::from_fn(|c| {
            (self.filter[c].sample(out[c], cutoff, self.sample_rate) + bass) * gain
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
