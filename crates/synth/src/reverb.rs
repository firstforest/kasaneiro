//! 残響(FDN: 8本の遅延を互いに混ぜながら回す)。長さは 48kHz での値。
//! 長さをゆっくり揺らし、伸びる音に金属的な共鳴が付かないようにする。

use crate::filter::Smooth;
use std::f32::consts::TAU;

const LINES: usize = 8;
const LENGTHS: [f32; LINES] = [
    1789.0, 2203.0, 2677.0, 3191.0, 3739.0, 4337.0, 5003.0, 5737.0,
];
/// 1/1000 に減るまでの秒数
const RING_SECS: f32 = 3.4;
/// 高い音ほど早く消す度合い
const DAMP: f32 = 0.45;
const SWAY_HZ: f32 = 0.45;
const SWAY: f32 = 9.0;
/// 入口で音の粒を散らす全域通過(長さ, 係数)
const DIFFUSERS: [(f32, f32); 4] = [(229.0, 0.75), (173.0, 0.75), (613.0, 0.625), (449.0, 0.625)];
/// [手前の音, それ以外]。手前の音は響きを遅らせ、直接の音と分ける
const PREDELAY_SECS: [f32; 2] = [0.04, 0.02];
const GAIN: f32 = 0.33;
/// これより低い音は響かせると濁る
const LOW_CUT_HZ: f32 = 220.0;

struct Line {
    buffer: Vec<f32>,
    pos: usize,
}

impl Line {
    fn new(len: f32) -> Self {
        Self {
            buffer: vec![0.0; (len as usize).max(1)],
            pos: 0,
        }
    }

    fn read(&self) -> f32 {
        self.buffer[self.pos]
    }

    /// `delay` サンプル前の値(端数は補間)
    fn read_at(&self, delay: f32) -> f32 {
        let len = self.buffer.len();
        let whole = delay as usize;
        let near = self.buffer[(self.pos + len - whole) % len];
        let far = self.buffer[(self.pos + len - whole - 1) % len];
        near + (far - near) * (delay - whole as f32)
    }

    fn write(&mut self, x: f32) {
        self.buffer[self.pos] = x;
        self.pos = (self.pos + 1) % self.buffer.len();
    }
}

struct Loop {
    line: Line,
    delay: f32,
    keep: f32,
    low: f32,
}

pub(crate) struct Reverb {
    sample_rate: f32,
    predelay: [Line; 2],
    low: Smooth,
    diffusers: [Line; 4],
    loops: [Loop; LINES],
    sway: f32,
}

impl Reverb {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let scale = sample_rate / 48000.0;
        Self {
            sample_rate,
            predelay: PREDELAY_SECS.map(|secs| Line::new(secs * sample_rate)),
            low: Smooth::new(0.0, 1.0 / (TAU * LOW_CUT_HZ), sample_rate),
            diffusers: DIFFUSERS.map(|(len, _)| Line::new(len * scale)),
            loops: LENGTHS.map(|len| {
                let delay = len * scale;
                Loop {
                    line: Line::new(delay + SWAY + 4.0),
                    delay,
                    keep: 0.001f32.powf(delay / sample_rate / RING_SECS),
                    low: 0.0,
                }
            }),
            sway: 0.0,
        }
    }

    /// `x` は [手前の音, それ以外]
    pub(crate) fn sample(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut input = 0.0;
        for (line, x) in self.predelay.iter_mut().zip(x) {
            input += line.read();
            line.write(x * GAIN);
        }
        self.low.aim(input);
        input -= self.low.step();
        for (line, (_, k)) in self.diffusers.iter_mut().zip(DIFFUSERS) {
            let y = line.read();
            let inner = input - k * y;
            line.write(inner);
            input = y + k * inner;
        }
        self.sway = (self.sway + SWAY_HZ / self.sample_rate).fract();
        let mut out = [0.0; LINES];
        for (i, (l, out)) in self.loops.iter_mut().zip(&mut out).enumerate() {
            let sway = (TAU * (self.sway + i as f32 / LINES as f32)).sin() * SWAY;
            let y = l.line.read_at(l.delay + sway);
            l.low = y * (1.0 - DAMP) + l.low * DAMP;
            // 極小の値は計算が極端に遅くなるので 0 に切る
            if l.low.abs() < 1e-15 {
                l.low = 0.0;
            }
            *out = l.low * l.keep;
        }
        let shared = out.iter().sum::<f32>() * 2.0 / LINES as f32;
        for (l, out) in self.loops.iter_mut().zip(out) {
            l.line.write(input + out - shared);
        }
        [0, 1].map(|c| out[c] - out[c + 2] + out[c + 4] - out[c + 6])
    }
}
