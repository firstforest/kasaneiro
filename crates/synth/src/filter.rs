use std::f32::consts::PI;

/// 目標へ指数で近づく値
#[derive(Clone, Copy)]
pub struct Smooth {
    pub target: f32,
    value: f32,
    rate: f32,
}

impl Smooth {
    /// `tau` は時定数(秒)
    pub fn new(value: f32, tau: f32, sample_rate: f32) -> Self {
        Self {
            target: value,
            value,
            rate: Self::rate(tau, sample_rate),
        }
    }

    fn rate(tau: f32, sample_rate: f32) -> f32 {
        1.0 - (-1.0 / (tau * sample_rate)).exp()
    }

    pub fn set_tau(&mut self, tau: f32, sample_rate: f32) {
        self.rate = Self::rate(tau, sample_rate);
    }

    pub fn jump(&mut self, value: f32) {
        self.target = value;
        self.value = value;
    }

    pub fn step(&mut self) -> f32 {
        self.value += (self.target - self.value) * self.rate;
        self.value
    }
}

/// 12dB/oct のローパス(状態変数型)。周波数を毎サンプル変えても発散しない
#[derive(Clone, Copy, Default)]
pub struct Lowpass {
    a: f32,
    b: f32,
}

impl Lowpass {
    pub fn sample(&mut self, x: f32, cutoff: f32, sample_rate: f32) -> f32 {
        const DAMP: f32 = std::f32::consts::SQRT_2;
        let g = (PI * (cutoff / sample_rate).min(0.45)).tan();
        let k = 1.0 / (1.0 + g * (g + DAMP));
        let v3 = x - self.b;
        let v1 = k * self.a + g * k * v3;
        let v2 = self.b + g * v1;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        v2
    }
}
