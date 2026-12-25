use std::f32::consts::TAU;

const TREMOLO_HZ: f32 = 3.6;
const TREMOLO: f32 = 0.16;
const SWEEP_HZ: f32 = 0.55;
/// 重ねる音の遅れと、その揺れ(秒)
const DELAY_SECS: f32 = 0.0146;
const SWEEP_SECS: f32 = 0.004;

/// 電子ピアノの広がり: 左右へ揺れる音量と、遅れを揺らして重ねた音
pub(crate) struct Chorus {
    sample_rate: f32,
    buffer: Vec<[f32; 2]>,
    pos: usize,
    tremolo: f32,
    sweep: f32,
}

impl Chorus {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let len = (DELAY_SECS + SWEEP_SECS) * sample_rate;
        Self {
            sample_rate,
            buffer: vec![[0.0; 2]; len as usize + 3],
            pos: 0,
            tremolo: 0.0,
            sweep: 0.0,
        }
    }

    pub(crate) fn sample(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.tremolo = (self.tremolo + TREMOLO_HZ / self.sample_rate).fract();
        self.sweep = (self.sweep + SWEEP_HZ / self.sample_rate).fract();
        let sway = TREMOLO * (self.tremolo * TAU).sin();
        let x = [x[0] * (1.0 + sway), x[1] * (1.0 - sway)];
        self.buffer[self.pos] = x;
        let len = self.buffer.len();
        let out = std::array::from_fn(|c| {
            let turn = ((self.sweep + 0.25 * c as f32) * TAU).sin();
            let delay = (DELAY_SECS + SWEEP_SECS * turn) * self.sample_rate;
            let whole = delay as usize;
            let near = self.buffer[(self.pos + len - whole) % len][c];
            let far = self.buffer[(self.pos + len - whole - 1) % len][c];
            x[c] * 0.75 + (near + (far - near) * (delay - whole as f32)) * 0.5
        });
        self.pos = (self.pos + 1) % len;
        out
    }
}
