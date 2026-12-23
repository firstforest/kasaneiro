//! 残響(Freeverb: 並列のくし形フィルタ8本 → 直列の全域通過4本)。長さは 44.1kHz での値。

use crate::filter::Smooth;
use std::f32::consts::TAU;

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
/// 右だけ長さをずらして広がりを出す
const SPREAD: usize = 23;
const FEEDBACK: f32 = 0.93;
const DAMP: f32 = 0.45;
const INPUT_GAIN: f32 = 0.045;
const PREDELAY_SECS: f32 = 0.025;
/// 伸びる音は左右で違う共鳴をして片寄るので、この割合だけ混ぜる
const BLEND: f32 = 0.3;
/// これより低い音は響かせると濁る
const LOW_CUT_HZ: f32 = 200.0;

struct Line {
    buffer: Vec<f32>,
    pos: usize,
}

impl Line {
    fn new(len: usize) -> Self {
        Self {
            buffer: vec![0.0; len.max(1)],
            pos: 0,
        }
    }

    fn read(&self) -> f32 {
        self.buffer[self.pos]
    }

    fn write(&mut self, x: f32) {
        self.buffer[self.pos] = x;
        self.pos = (self.pos + 1) % self.buffer.len();
    }
}

struct Channel {
    combs: [(Line, f32); 8],
    allpasses: [Line; 4],
}

impl Channel {
    fn new(scale: f32, spread: usize) -> Self {
        let line = |len: usize| Line::new(((len + spread) as f32 * scale) as usize);
        Self {
            combs: COMBS.map(|len| (line(len), 0.0)),
            allpasses: ALLPASSES.map(line),
        }
    }

    fn sample(&mut self, x: f32) -> f32 {
        let mut out = 0.0;
        for (line, low) in &mut self.combs {
            let y = line.read();
            // 無音に近づいたときの極小の値は計算が極端に遅くなるので 0 に切る
            *low = y * (1.0 - DAMP) + *low * DAMP;
            if low.abs() < 1e-15 {
                *low = 0.0;
            }
            line.write(x + *low * FEEDBACK);
            out += y;
        }
        for line in &mut self.allpasses {
            let y = line.read();
            line.write(out + y * 0.5);
            out = y - out;
        }
        out
    }
}

pub struct Reverb {
    predelay: Line,
    low: Smooth,
    channels: [Channel; 2],
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        let scale = sample_rate / 44100.0;
        Self {
            predelay: Line::new((PREDELAY_SECS * sample_rate) as usize),
            low: Smooth::new(0.0, 1.0 / (TAU * LOW_CUT_HZ), sample_rate),
            channels: [Channel::new(scale, 0), Channel::new(scale, SPREAD)],
        }
    }

    pub fn sample(&mut self, x: [f32; 2]) -> [f32; 2] {
        let dry = (x[0] + x[1]) * INPUT_GAIN;
        self.low.target = dry;
        let input = self.predelay.read();
        self.predelay.write(dry - self.low.step());
        let [l, r] = &mut self.channels;
        let (l, r) = (l.sample(input), r.sample(input));
        [l + (r - l) * BLEND, r + (l - r) * BLEND]
    }
}
