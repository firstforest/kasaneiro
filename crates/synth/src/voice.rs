use crate::filter::{Lowpass, Smooth};
use music::{Instrument, Note, Place};
use std::f32::consts::{FRAC_PI_4, PI, TAU};

/// 音の長さの終わりで、始まりの約 1/1000 になる
const DECAY: f32 = 6.9;
/// 弦が鳴らせるいちばん低い音。これより低い音はこの高さになる
const LOWEST_HZ: f32 = 40.0;
/// 1音に重ねる2本の弦のずれ(±1 セント)。余韻にゆっくりしたうなりが出る
const PAIR: [f32; 2] = [1.000_578, 0.999_422];
/// これだけの大きさを、強くはじいた・吹いたとみなす
const LOUD_HARP: f32 = 0.36;
const LOUD_WHISTLE: f32 = 0.05;

/// 1音
pub(crate) struct Voice {
    sample_rate: f32,
    instrument: Instrument,
    place: Place,
    phase: f32,
    step: f32,
    /// 鳴り始めの大きさ。弦はそれ自体が減衰するのでこちらを掛ける
    peak: f32,
    /// 今の大きさの目安
    amp: f32,
    /// 1サンプルごとの減り
    fall: f32,
    age: f32,
    secs: f32,
    attack_secs: f32,
    gain: [f32; 2],
    noise: u32,
    fm: Fm,
    strings: [Pluck; 2],
    breath: [Smooth; 2],
}

/// 2つの正弦波の周波数変調
struct Fm {
    phase: f32,
    ratio: f32,
    index: f32,
    index_fall: f32,
}

/// はじいた弦(Karplus-Strong): 1周期ぶんの雑音を、高域を削りながら回し続ける
struct Pluck {
    line: Vec<f32>,
    len: usize,
    pos: usize,
    /// 周期の端数を作る全域通過
    tune: f32,
    tuned: [f32; 2],
    past: [f32; 2],
    keep: f32,
    /// 高域の残りやすさ。0..1
    bright: f32,
}

impl Voice {
    pub(crate) fn new(sample_rate: f32, seed: u32) -> Self {
        Self {
            sample_rate,
            instrument: Instrument::Bell,
            place: Place::Front,
            phase: 0.0,
            step: 0.0,
            peak: 0.0,
            amp: 0.0,
            fall: 0.0,
            age: 0.0,
            secs: 0.0,
            attack_secs: 0.0,
            gain: [0.0; 2],
            noise: seed.wrapping_mul(0x9e37_79b9) | 1,
            fm: Fm {
                phase: 0.0,
                ratio: 0.0,
                index: 0.0,
                index_fall: 0.0,
            },
            strings: std::array::from_fn(|_| Pluck::new(sample_rate)),
            breath: [Smooth::new(0.0, 1.0, sample_rate); 2],
        }
    }

    pub(crate) fn start(&mut self, note: &Note, hz: f32) {
        let sr = self.sample_rate;
        let angle = (note.pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
        let secs = note.secs.max(0.01);
        self.instrument = note.instrument;
        self.place = note.place;
        self.phase = 0.0;
        self.step = hz / sr;
        self.peak = note.amp;
        self.amp = note.amp;
        self.age = 0.0;
        self.secs = secs;
        self.attack_secs = note.attack.max(0.002);
        self.gain = [angle.cos(), angle.sin()];
        self.fall = (-DECAY / (secs * sr)).exp();
        match note.instrument {
            Instrument::Bell => {
                self.fm = Fm {
                    phase: 0.0,
                    ratio: note.timbre.ratio,
                    index: note.timbre.index,
                    index_fall: (-DECAY * 1.6 / (secs * sr)).exp(),
                };
            }
            Instrument::Harp => {
                let hz = hz.clamp(LOWEST_HZ, sr / 8.0);
                // 高い弦ほど早く消える
                let ring = secs * (294.0 / hz).sqrt();
                self.fall = (-DECAY / (ring * sr)).exp();
                let bright = (0.3 + 0.5 * note.timbre.index).clamp(0.0, 1.0);
                let place = (0.45 / note.timbre.ratio.max(1.0)).max(0.08);
                let force = (note.amp / LOUD_HARP).clamp(0.05, 1.3);
                for (string, detune) in self.strings.iter_mut().zip(PAIR) {
                    string.pluck(hz * detune, ring, bright, place, force, &mut self.noise, sr);
                }
            }
            Instrument::Whistle => {
                // 息の雑音を、音の高さのまわりだけ残す
                self.breath = [hz * 1.2, hz * 0.8].map(|f| Smooth::new(0.0, 1.0 / (TAU * f), sr));
            }
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.amp > 1e-5
    }

    pub(crate) fn instrument(&self) -> Instrument {
        self.instrument
    }

    pub(crate) fn place(&self) -> Place {
        self.place
    }

    pub(crate) fn level(&self) -> f32 {
        self.amp
    }

    /// `wow` は音程の揺れの比。弦は長さを変えられないので揺らさない
    pub(crate) fn sample(&mut self, wow: f32) -> [f32; 2] {
        let x = match self.instrument {
            Instrument::Bell => self.bell(wow),
            Instrument::Harp => {
                self.strings.iter_mut().map(Pluck::sample).sum::<f32>()
                    * 0.5
                    * self.peak
                    * self.attack()
            }
            Instrument::Whistle => self.whistle(wow),
        };
        self.age += 1.0 / self.sample_rate;
        if self.instrument != Instrument::Whistle {
            self.amp *= self.fall;
        } else if self.age >= self.secs {
            self.amp = 0.0;
        }
        self.gain.map(|g| x * g)
    }

    fn attack(&self) -> f32 {
        (self.age / self.attack_secs).min(1.0)
    }

    fn bell(&mut self, wow: f32) -> f32 {
        let bend = self.fm.index * (self.fm.phase * TAU).sin();
        let x = (self.phase * TAU + bend).sin() * self.amp * self.attack();
        self.phase = (self.phase + self.step * wow).fract();
        self.fm.phase = (self.fm.phase + self.step * self.fm.ratio * wow).fract();
        self.fm.index *= self.fm.index_fall;
        x
    }

    fn whistle(&mut self, wow: f32) -> f32 {
        // ビブラートは吹き始めから少し遅れて深くなる
        let sway = (self.age * 5.0 * TAU).sin() * ((self.age - 0.3) / 0.5).clamp(0.0, 1.0);
        let release = ((self.secs - self.age) / (self.secs * 0.4)).clamp(0.0, 1.0);
        let swell = |t: f32| 0.5 - 0.5 * (t * PI).cos();
        let envelope = swell(self.attack()) * swell(release) * (1.0 + 0.08 * sway);
        let a = self.phase * TAU;
        // 弱く吹くほど正弦波に近い
        let force = (self.peak / LOUD_WHISTLE).min(1.0);
        let (second, third) = (0.12 + 0.23 * force, 0.03 + 0.12 * force);
        let tone = a.sin() + second * (a * 2.0).sin() + third * (a * 3.0).sin();
        self.breath[0].aim(white(&mut self.noise));
        let low = self.breath[0].step();
        self.breath[1].aim(low);
        let air = low - self.breath[1].step();
        // 6 セントの揺れ
        self.phase = (self.phase + self.step * wow * (1.0 + 0.0035 * sway)).fract();
        (tone + air * 0.25) * envelope * self.amp
    }
}

fn white(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as f32 / u32::MAX as f32 * 2.0 - 1.0
}

impl Pluck {
    fn new(sample_rate: f32) -> Self {
        Self {
            line: vec![0.0; (sample_rate / LOWEST_HZ) as usize + 2],
            len: 1,
            pos: 0,
            tune: 0.0,
            tuned: [0.0; 2],
            past: [0.0; 2],
            keep: 0.0,
            bright: 0.0,
        }
    }

    /// `place` は弦のどこをはじくか(端 0..中央 0.5)。`force` が大きいほど硬い音で始まる
    #[allow(clippy::too_many_arguments)]
    fn pluck(
        &mut self,
        hz: f32,
        ring: f32,
        bright: f32,
        place: f32,
        force: f32,
        noise: &mut u32,
        sr: f32,
    ) {
        // 高域を削るフィルタで1サンプル遅れる
        let period = sr / hz - 1.0;
        let len = ((period - 0.1) as usize).clamp(2, self.line.len());
        let rest = period - len as f32;
        let mut soft = [Lowpass::default(); 2];
        // 同じ雑音を2周流し、フィルタの立ち上がりの段差を残さない
        let seed = *noise;
        for _ in 0..2 {
            *noise = seed;
            for i in 0..len {
                let x = white(noise);
                let x = soft[0].sample(x, 1800.0 + 1800.0 * force, sr);
                self.line[i] = soft[1].sample(x, 3500.0 + 3000.0 * force, sr);
            }
        }
        // はじいた所に節を持つ倍音は鳴らない
        let offset = ((len as f32 * place) as usize).max(1);
        let line = &mut self.line[..len];
        let mut sum = 0.0;
        for i in (offset..len).rev() {
            line[i] -= line[i - offset];
        }
        for x in line.iter() {
            sum += x;
        }
        let mean = sum / len as f32;
        let mut power = 0.0;
        for x in line.iter_mut() {
            *x -= mean;
            power += *x * *x;
        }
        // 雑音の出方によらず同じ大きさにする
        let level = 0.7 / (power / len as f32).sqrt().max(1e-6);
        for x in line.iter_mut() {
            *x *= level;
        }
        self.len = len;
        self.pos = 0;
        self.tune = (1.0 - rest) / (1.0 + rest);
        self.tuned = [0.0; 2];
        self.past = [0.0; 2];
        self.keep = (-DECAY / (ring * hz)).exp();
        self.bright = bright;
    }

    fn sample(&mut self) -> f32 {
        let x = self.line[self.pos];
        let y = self.tune * (x - self.tuned[1]) + self.tuned[0];
        self.tuned = [x, y];
        let [one, two] = self.past;
        let (h0, h1) = ((1.0 + self.bright) / 2.0, (1.0 - self.bright) / 4.0);
        let back = self.keep * (h0 * one + h1 * (y + two));
        self.past = [y, one];
        self.line[self.pos] = if back.abs() < 1e-15 { 0.0 } else { back };
        self.pos = (self.pos + 1) % self.len;
        y
    }
}
