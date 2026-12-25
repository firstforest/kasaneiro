use std::f32::consts::PI;

/// 目標へ指数で近づく値
#[derive(Clone, Copy)]
pub(crate) struct Smooth {
    target: f32,
    value: f32,
    rate: f32,
}

impl Smooth {
    /// `tau` は時定数(秒)
    pub(crate) fn new(value: f32, tau: f32, sample_rate: f32) -> Self {
        Self {
            target: value,
            value,
            rate: Self::rate(tau, sample_rate),
        }
    }

    fn rate(tau: f32, sample_rate: f32) -> f32 {
        1.0 - (-1.0 / (tau * sample_rate)).exp()
    }

    pub(crate) fn set_tau(&mut self, tau: f32, sample_rate: f32) {
        self.rate = Self::rate(tau, sample_rate);
    }

    pub(crate) fn aim(&mut self, target: f32) {
        self.target = target;
    }

    pub(crate) fn jump(&mut self, value: f32) {
        self.target = value;
        self.value = value;
    }

    pub(crate) fn value(&self) -> f32 {
        self.value
    }

    pub(crate) fn step(&mut self) -> f32 {
        self.value += (self.target - self.value) * self.rate;
        self.value
    }
}

/// 状態変数型のフィルタ。周波数を毎サンプル変えても発散しない
#[derive(Clone, Copy, Default)]
pub(crate) struct Filter {
    a: f32,
    b: f32,
}

pub(crate) struct Bands {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Filter {
    /// `q` は境目の鋭さ
    pub(crate) fn run(&mut self, x: f32, cutoff: f32, q: f32, sample_rate: f32) -> Bands {
        let damp = 1.0 / q;
        let g = (PI * (cutoff / sample_rate).min(0.45)).tan();
        let k = 1.0 / (1.0 + g * (g + damp));
        let band = k * (self.a + g * (x - self.b));
        let low = self.b + g * band;
        self.a = 2.0 * band - self.a;
        self.b = 2.0 * low - self.b;
        Bands {
            low,
            band,
            high: x - damp * band - low,
        }
    }
}
