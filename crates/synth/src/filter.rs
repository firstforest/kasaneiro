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

/// 12dB/oct のローパス(状態変数型)。周波数を毎サンプル変えても発散しない
#[derive(Clone, Copy, Default)]
pub(crate) struct Lowpass {
    a: f32,
    b: f32,
}

impl Lowpass {
    pub(crate) fn sample(&mut self, x: f32, cutoff: f32, sample_rate: f32) -> f32 {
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

/// ある高さのまわりだけを取り出す(山の高さは 1)
#[derive(Clone, Copy)]
pub(crate) struct Resonance {
    a: f32,
    b: f32,
    g: f32,
    amount: f32,
}

impl Resonance {
    /// 山の鋭さ(Q)の逆数
    const DAMP: f32 = 0.4;

    pub(crate) fn new(hz: f32, amount: f32, sample_rate: f32) -> Self {
        Self {
            a: 0.0,
            b: 0.0,
            g: (PI * hz / sample_rate).tan(),
            amount,
        }
    }

    pub(crate) fn sample(&mut self, x: f32) -> f32 {
        let k = 1.0 / (1.0 + self.g * (self.g + Self::DAMP));
        let v3 = x - self.b;
        let v1 = k * (self.a + self.g * v3);
        let v2 = self.b + self.g * v1;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        v1 * Self::DAMP * self.amount
    }
}
