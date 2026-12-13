//! シミュレーションの固定刻み時計。蒸発・拡散はステップ数で進むので、リフレッシュレートに依らず
//! 1/[`TICK_HZ`] 秒ごとに1刻みを出す。
//!
//! シミュが重くて追いつけないときは刻みを減らして時間の進みを遅らせる。刻みを増やして
//! 追いつこうとすると、その分フレームが伸びてさらに刻みが増える悪循環になるため。

/// 1秒あたりの刻み数(e2e と既存のストローク記録が前提にしている 60fps に合わせる)
pub const TICK_HZ: f32 = 60.0;

/// 1フレームで出す刻みの上限。超えた分は捨てて実時間より遅れることを許す
pub const MAX_TICKS_PER_FRAME: u32 = 4;

/// 早送りの倍率。60Hz で [`MAX_TICKS_PER_FRAME`] にちょうど収まる値
pub const FAST_FORWARD_SPEED: f32 = 4.0;

/// n 刻み(n ≧ 2)進めたフレームが n 刻み分の実時間のこの倍より長くかかったら、刻みを増やしても
/// 追いつけない(1刻みが 1/60 秒より重い)とみなして上限を n − 1 に下げる
const OVERRUN: f32 = 1.1;

/// 上限で刻みを捨てたフレームがこの数たまったら、上限を 1 上げて試す。試した先で追いつけなければ
/// 下げ直して待つ数を倍にし([`PROBE_WAIT_MAX`] まで)、収まればこの数に戻す。
/// フレーム時間だけからは「シミュが重い」と「画面の更新が遅い(30Hz など)」を見分けられないので、
/// 上げてみて確かめる
const PROBE_WAIT: u32 = 32;
const PROBE_WAIT_MAX: u32 = 1024;

#[derive(Clone, Copy, Debug)]
pub struct SimClock {
    /// 刻みに満たない積み残し(秒)
    carry: f32,
    /// いまの1フレームの刻みの上限(1..=[`MAX_TICKS_PER_FRAME`])。フレームの重さで上下する
    limit: u32,
    /// 前のフレームで出した刻み数(次の dt はそのフレームの所要時間)
    last: u32,
    /// 上限で刻みを捨てたフレームの数(上限を上げて試すまで数える)
    held: u32,
    /// 上限を上げて試すまでに待つ `held` の数
    wait: u32,
    /// 前のフレームは上限を上げて試したフレームか
    probing: bool,
}

impl Default for SimClock {
    fn default() -> Self {
        Self {
            carry: 0.0,
            limit: MAX_TICKS_PER_FRAME,
            last: 0,
            held: 0,
            wait: PROBE_WAIT,
            probing: false,
        }
    }
}

impl SimClock {
    /// フレームの経過時間 dt(秒。前のフレームの所要時間)を積み、このフレームで進める刻み数を返す
    pub fn advance(&mut self, dt: f32) -> u32 {
        let tick = 1.0 / TICK_HZ;
        let dt = dt.max(0.0);
        self.judge_last_frame(dt / tick);
        self.carry += dt;
        // 丸め誤差で 0.9999 刻みが 0 に落ちて 60Hz の刻みが 0,2,0,2 と揺れないよう少しだけ甘く数える
        let due = (self.carry / tick + 1e-3).floor();
        let ticks = if due > self.limit as f32 {
            self.carry = 0.0;
            self.held += 1;
            if self.held >= self.wait && self.limit < MAX_TICKS_PER_FRAME {
                self.limit += 1;
                self.held = 0;
                self.probing = true;
            }
            self.limit
        } else {
            self.carry -= due * tick;
            due as u32
        };
        self.last = ticks;
        ticks
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    /// 1刻みのフレームは遅くても下げない(下げる先がない)
    fn judge_last_frame(&mut self, frame_ticks: f32) {
        if self.last >= 2 && frame_ticks > self.last as f32 * OVERRUN {
            self.limit = self.last - 1;
            self.held = 0;
            if self.probing {
                self.wait = (self.wait * 2).min(PROBE_WAIT_MAX);
            }
        } else if self.probing {
            self.wait = PROBE_WAIT;
        }
        self.probing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(hz: f32, seconds: f32) -> u32 {
        let mut clock = SimClock::default();
        let frames = (hz * seconds).round() as u32;
        (0..frames).map(|_| clock.advance(1.0 / hz)).sum()
    }

    /// フレーム時間が「固定分 + 1刻みあたり」秒かかる画面を回し、後半の (刻み数, 経過秒) を返す
    fn simulate(fixed: f32, per_tick: f32, frames: u32) -> (u32, f32) {
        let mut clock = SimClock::default();
        let mut dt = 1.0 / TICK_HZ;
        let (mut ticks, mut time) = (0, 0.0);
        for i in 0..frames {
            let n = clock.advance(dt);
            // 60Hz の垂直同期
            dt = (fixed + per_tick * n as f32).max(1.0 / TICK_HZ);
            if i >= frames / 2 {
                ticks += n;
                time += dt;
            }
        }
        (ticks, time)
    }

    #[test]
    fn ticks_follow_wall_time_across_refresh_rates() {
        for hz in [30.0, 60.0, 75.0, 120.0, 144.0, 240.0] {
            let ticks = run(hz, 10.0);
            assert!((ticks as i32 - 600).abs() <= 1, "{hz}Hz: {ticks} 刻み");
        }
    }

    #[test]
    fn one_tick_per_frame_at_60hz() {
        let mut clock = SimClock::default();
        for _ in 0..1000 {
            assert_eq!(clock.advance(1.0 / 60.0), 1);
        }
    }

    #[test]
    fn fast_forward_fills_the_frame_at_60hz() {
        let mut clock = SimClock::default();
        for _ in 0..1000 {
            assert_eq!(
                clock.advance(FAST_FORWARD_SPEED / 60.0),
                FAST_FORWARD_SPEED as u32
            );
        }
        assert_eq!(clock.limit(), MAX_TICKS_PER_FRAME);
    }

    #[test]
    fn long_frame_is_capped() {
        let mut clock = SimClock::default();
        assert_eq!(clock.advance(1.0), MAX_TICKS_PER_FRAME);
        assert_eq!(clock.advance(0.0), 0);
    }

    #[test]
    fn heavy_sim_settles_at_one_tick_per_frame() {
        for (fixed, per_tick) in [(0.005, 0.025), (0.005, 0.018)] {
            let (ticks, time) = simulate(fixed, per_tick, 2000);
            let frames = 1000.0;
            assert!(ticks as f32 <= frames * 1.02, "{per_tick}: {ticks} 刻み");
            assert!(time / frames < (fixed + per_tick) * 1.02, "{per_tick}");
        }
    }

    #[test]
    fn light_sim_keeps_wall_time() {
        let (ticks, time) = simulate(0.008, 0.011, 2000);
        let due = time * TICK_HZ;
        assert!((ticks as f32 - due).abs() <= due * 0.02, "{ticks} / {due}");
    }

    #[test]
    fn limit_recovers_when_load_drops() {
        let mut clock = SimClock::default();
        let mut dt = 1.0 / TICK_HZ;
        for _ in 0..100 {
            let n = clock.advance(dt);
            dt = 0.005 + 0.025 * n as f32;
        }
        assert_eq!(clock.limit(), 1);
        for _ in 0..400 {
            clock.advance(1.0 / 30.0);
        }
        let ticks: u32 = (0..300).map(|_| clock.advance(1.0 / 30.0)).sum();
        assert_eq!(ticks, 600);
    }

    #[test]
    fn single_hitch_keeps_limit() {
        let mut clock = SimClock::default();
        for _ in 0..10 {
            clock.advance(1.0 / 60.0);
        }
        clock.advance(0.5);
        clock.advance(1.0 / 60.0);
        assert_eq!(clock.limit(), MAX_TICKS_PER_FRAME);
    }
}
