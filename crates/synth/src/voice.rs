use crate::filter::Filter;
use music::{Instrument, Note, Place};
use std::f32::consts::{FRAC_PI_4, PI, TAU};

/// 中央に置いた音が、左右それぞれでほぼ元の大きさになる倍率
const PAN_GAIN: f32 = 1.3;
/// これだけの大きさの電子ピアノを、強く弾いたとみなす
const LOUD_KEYS: f32 = 0.2;
/// `timbre.index` がこの値のとき、電子ピアノと硝子は素の明るさになる
const PLAIN_INDEX: f32 = 0.8;

/// 1音
pub(crate) struct Voice {
    sample_rate: f32,
    instrument: Instrument,
    place: Place,
    hz: f32,
    amp: f32,
    secs: f32,
    ratio: f32,
    index: f32,
    gain: [f32; 2],
    /// 鳴り始めからの秒数
    age: f32,
    /// 鳴り終わる秒数
    end: f32,
    /// 今の大きさの目安
    level: f32,
    phase: [f32; 3],
    filters: [Filter; 2],
    noise: u32,
}

impl Voice {
    pub(crate) fn new(sample_rate: f32, seed: u32) -> Self {
        Self {
            sample_rate,
            instrument: Instrument::Keys,
            place: Place::Front,
            hz: 0.0,
            amp: 0.0,
            secs: 0.0,
            ratio: 0.0,
            index: 0.0,
            gain: [0.0; 2],
            age: 0.0,
            end: 0.0,
            level: 0.0,
            phase: [0.0; 3],
            filters: [Filter::default(); 2],
            noise: seed.wrapping_mul(0x9e37_79b9) | 1,
        }
    }

    pub(crate) fn start(&mut self, note: &Note, hz: f32) {
        let angle = (note.pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
        self.instrument = note.instrument;
        self.place = note.place;
        self.hz = hz;
        self.amp = note.amp;
        self.secs = note.secs.max(0.01);
        self.ratio = note.timbre.ratio;
        self.index = note.timbre.index;
        self.gain = [angle.cos() * PAN_GAIN, angle.sin() * PAN_GAIN];
        self.age = 0.0;
        self.end = match note.instrument {
            Instrument::Keys => self.secs + 0.5,
            Instrument::Glass => self.secs + 0.35,
            Instrument::Bell | Instrument::Soft | Instrument::Bass => self.secs,
            Instrument::Kick => 1.0,
            Instrument::Snare => 0.7,
            Instrument::Hat => self.secs * 8.0,
        };
        self.level = note.amp;
        self.phase = [0.0; 3];
        self.filters = [Filter::default(); 2];
    }

    pub(crate) fn active(&self) -> bool {
        self.age < self.end
    }

    pub(crate) fn instrument(&self) -> Instrument {
        self.instrument
    }

    pub(crate) fn place(&self) -> Place {
        self.place
    }

    pub(crate) fn level(&self) -> f32 {
        if self.active() { self.level } else { 0.0 }
    }

    pub(crate) fn sample(&mut self) -> [f32; 2] {
        let (x, envelope) = match self.instrument {
            Instrument::Keys => self.keys(),
            Instrument::Glass => self.glass(),
            Instrument::Bell => self.bell(),
            Instrument::Soft => self.soft(),
            Instrument::Bass => self.bass(),
            Instrument::Kick => self.kick(),
            Instrument::Snare => self.snare(),
            Instrument::Hat => self.hat(),
        };
        self.level = envelope * self.amp;
        self.age += 1.0 / self.sample_rate;
        self.gain.map(|g| x * self.level * g)
    }

    /// `i` 番目の発振器を進めた正弦波。`bend` は位相のずれ(ラジアン)
    fn sine(&mut self, i: usize, hz: f32, bend: f32) -> f32 {
        self.phase[i] = (self.phase[i] + hz / self.sample_rate).fract();
        (self.phase[i] * TAU + bend).sin()
    }

    fn fall(&self, secs: f32) -> f32 {
        (-self.age / secs).exp()
    }

    fn rise(&self, secs: f32) -> f32 {
        (self.age / secs).min(1.0)
    }

    /// 音の終わりへ向けて `secs` かけて閉じる
    fn close(&self, secs: f32) -> f32 {
        ((self.end - self.age) / secs).clamp(0.0, 1.0)
    }

    fn brightness(&self) -> f32 {
        0.6 + 0.4 * self.index / PLAIN_INDEX
    }

    /// 強く弾くほど明るい本体と、打った瞬間だけの金属の響き
    fn keys(&mut self) -> (f32, f32) {
        let force = (self.amp / LOUD_KEYS).min(1.2) * self.brightness();
        let tine = self.sine(2, self.hz * 7.0, 0.0) * self.fall(0.09) * 0.22 * force;
        let depth = (0.35 + 1.3 * force) * self.fall(0.7) + 0.12;
        let bend = depth * self.sine(1, self.hz * 1.001, 0.0) + tine;
        let x = self.sine(0, self.hz, bend);
        // 高い音ほど早く消える
        let ring = 1.0 / (1.6 * (self.hz / 330.0).powf(0.4));
        (x, self.rise(0.003) * self.fall(ring) * self.close(0.5))
    }

    /// ビブラートは少し遅れて深くなる
    fn glass(&mut self) -> (f32, f32) {
        let deep = ((self.age - 0.25) / 0.4).clamp(0.0, 1.0);
        let hz = self.hz * (1.0 + 0.0022 * (self.age * 4.8 * TAU).sin() * deep);
        let depth = (0.9 * self.fall(0.35) + 0.18) * self.brightness();
        let bend = depth * self.sine(1, hz * 2.0, 0.0);
        let shine = 0.06 * self.sine(2, self.hz * 3.0, 0.0) * self.fall(0.8);
        let x = self.sine(0, hz, bend) + shine;
        let body = 0.35 + 0.65 * self.fall(0.5);
        (x, self.rise(0.012) * body * self.close(0.35))
    }

    fn bell(&mut self) -> (f32, f32) {
        let depth = self.index * self.fall(self.secs * 0.12);
        let bend = depth * self.sine(1, self.hz * self.ratio, 0.0);
        let x = self.sine(0, self.hz, bend);
        // 音の長さの終わりで、始まりの約 1/400 になる
        let envelope = self.rise(0.003) * self.fall(self.secs / 6.0);
        (x, envelope * self.close(0.02))
    }

    fn soft(&mut self) -> (f32, f32) {
        let swell = |t: f32| 0.5 - 0.5 * (t * PI).cos();
        let bright = self.brightness();
        let sway = 1.0 + 0.0015 * (self.age * 4.2 * TAU).sin();
        let x = self.sine(0, self.hz * sway, 0.0)
            + 0.22 * bright * self.sine(1, self.hz * 2.0 * sway, 0.0)
            + 0.08 * bright * self.sine(2, self.hz * 3.003 * sway, 0.0);
        let attack = (self.secs * 0.15).min(0.3);
        (
            x,
            swell(self.rise(attack)) * swell(self.close(self.secs * 0.6)),
        )
    }

    fn bass(&mut self) -> (f32, f32) {
        let x = self.sine(0, self.hz, 0.0)
            + 0.28 * self.sine(1, self.hz * 2.0, 0.0)
            + 0.08 * self.sine(2, self.hz * 3.0, 0.0);
        let body = 0.6 + 0.4 * self.fall(0.4);
        (
            (x * 1.2).tanh(),
            self.rise(0.012) * self.close(0.08) * body / PAN_GAIN,
        )
    }

    /// 音程が一気に落ちる胴と、叩いた瞬間の雑音
    fn kick(&mut self) -> (f32, f32) {
        let hz = 47.0 + 95.0 * self.fall(0.022);
        let body = self.sine(0, hz, 0.0) * self.fall(0.17) * self.rise(0.0015);
        let noise = white(&mut self.noise);
        let click = self.filters[0]
            .run(noise, 1800.0, 0.7, self.sample_rate)
            .low;
        (
            (body * 1.6).tanh() * 0.8 + click * self.fall(0.006) * 0.35,
            self.close(0.05),
        )
    }

    fn snare(&mut self) -> (f32, f32) {
        let body = self.sine(0, 185.0, 0.0) * self.fall(0.06) * 0.5;
        let noise = white(&mut self.noise);
        let [low, high] = &mut self.filters;
        let rattle = low.run(noise, 1900.0, 0.8, self.sample_rate).band
            + 0.35 * high.run(noise, 5200.0, 0.7, self.sample_rate).band;
        let snap = self.fall(0.085) * 0.8 + self.fall(0.02) * 0.5;
        (body + rattle * snap, self.close(0.05))
    }

    fn hat(&mut self) -> (f32, f32) {
        let noise = white(&mut self.noise);
        let [cut, soften] = &mut self.filters;
        let x = cut.run(noise, 7800.0, 0.8, self.sample_rate).high;
        let x = soften.run(x, 12500.0, 0.7, self.sample_rate).low;
        (x, self.rise(0.001) * self.fall(self.secs))
    }
}

fn white(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as f32 / u32::MAX as f32 * 2.0 - 1.0
}
