use music::Note;
use std::f32::consts::{FRAC_PI_4, TAU};

const ATTACK_SECS: f32 = 0.008;
/// 音の長さの終わりで、始まりの約 1/1000 になる
const DECAY: f32 = 6.9;

/// 減衰する1音
#[derive(Clone, Copy)]
pub struct Voice {
    phase: f32,
    mod_phase: f32,
    step: f32,
    mod_step: f32,
    index: f32,
    /// 1サンプルごとの変調の深さの減り
    index_fall: f32,
    amp: f32,
    fall: f32,
    attack: f32,
    attack_step: f32,
    gain: [f32; 2],
}

impl Voice {
    pub const SILENT: Self = Self {
        phase: 0.0,
        mod_phase: 0.0,
        step: 0.0,
        mod_step: 0.0,
        index: 0.0,
        index_fall: 0.0,
        amp: 0.0,
        fall: 0.0,
        attack: 0.0,
        attack_step: 0.0,
        gain: [0.0; 2],
    };

    pub fn new(note: &Note, hz: f32, sample_rate: f32) -> Self {
        let angle = (note.pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
        let secs = note.secs.max(ATTACK_SECS);
        Self {
            step: hz / sample_rate,
            mod_step: hz * note.timbre.ratio / sample_rate,
            index: note.timbre.index,
            index_fall: (-DECAY * 1.6 / (secs * sample_rate)).exp(),
            amp: note.amp,
            fall: (-DECAY / (secs * sample_rate)).exp(),
            attack_step: 1.0 / (ATTACK_SECS * sample_rate),
            gain: [angle.cos(), angle.sin()],
            ..Self::SILENT
        }
    }

    pub fn active(&self) -> bool {
        self.amp > 1e-5
    }

    pub fn level(&self) -> f32 {
        self.amp
    }

    pub fn sample(&mut self) -> [f32; 2] {
        let bend = self.index * (self.mod_phase * TAU).sin();
        self.attack = (self.attack + self.attack_step).min(1.0);
        let x = (self.phase * TAU + bend).sin() * self.amp * self.attack;
        self.phase = (self.phase + self.step).fract();
        self.mod_phase = (self.mod_phase + self.mod_step).fract();
        self.index *= self.index_fall;
        self.amp *= self.fall;
        self.gain.map(|g| x * g)
    }
}
