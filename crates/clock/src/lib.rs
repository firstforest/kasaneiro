pub mod rush;
pub mod water_level;

/// エンジンのテストと記録済みのストロークがこの刻みを前提にしている
pub const TICK_HZ: f32 = 60.0;

pub const MAX_TICKS_PER_FRAME: u32 = 4;

pub const FAST_FORWARD_SPEED: f32 = MAX_TICKS_PER_FRAME as f32;

const OVERRUN_RATIO: f32 = 1.1;

/// フレーム時間だけからは「シミュが重い」と「画面の更新が遅い」を見分けられないので、上限を上げてみて確かめる
const FRAMES_BEFORE_PROBE: u32 = 32;
const FRAMES_BEFORE_PROBE_MAX: u32 = 1024;

/// 0.9999 刻みが 0 に落ちて、60Hz の刻みが 0,2,0,2 と揺れるのを防ぐ
const ROUNDING_TOLERANCE_TICKS: f32 = 1e-3;

#[derive(Clone, Copy, Debug)]
pub struct SimClock {
    carry_secs: f32,
    limit: u32,
    last_ticks: u32,
    capped_frames: u32,
    frames_before_probe: u32,
    probing: bool,
}

impl Default for SimClock {
    fn default() -> Self {
        Self {
            carry_secs: 0.0,
            limit: MAX_TICKS_PER_FRAME,
            last_ticks: 0,
            capped_frames: 0,
            frames_before_probe: FRAMES_BEFORE_PROBE,
            probing: false,
        }
    }
}

impl SimClock {
    pub fn advance(&mut self, last_frame_secs: f32) -> u32 {
        let tick = 1.0 / TICK_HZ;
        let last_frame_secs = last_frame_secs.max(0.0);
        self.judge_last_frame(last_frame_secs / tick);
        self.carry_secs += last_frame_secs;
        let due = (self.carry_secs / tick + ROUNDING_TOLERANCE_TICKS).floor();
        let ticks = if due > self.limit as f32 {
            self.carry_secs = 0.0;
            self.capped_frames += 1;
            if self.capped_frames >= self.frames_before_probe && self.limit < MAX_TICKS_PER_FRAME {
                self.limit += 1;
                self.capped_frames = 0;
                self.probing = true;
            }
            self.limit
        } else {
            self.carry_secs -= due * tick;
            due as u32
        };
        self.last_ticks = ticks;
        ticks
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    fn judge_last_frame(&mut self, frame_ticks: f32) {
        let can_lower_limit = self.last_ticks >= 2;
        if can_lower_limit && frame_ticks > self.last_ticks as f32 * OVERRUN_RATIO {
            self.limit = self.last_ticks - 1;
            self.capped_frames = 0;
            if self.probing {
                self.frames_before_probe =
                    (self.frames_before_probe * 2).min(FRAMES_BEFORE_PROBE_MAX);
            }
        } else if self.probing {
            self.frames_before_probe = FRAMES_BEFORE_PROBE;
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

    fn ticks_and_secs_in_second_half(fixed: f32, per_tick: f32, frames: u32) -> (u32, f32) {
        let mut clock = SimClock::default();
        let mut dt = 1.0 / TICK_HZ;
        let (mut ticks, mut time) = (0, 0.0);
        for i in 0..frames {
            let n = clock.advance(dt);
            let vsync_interval = 1.0 / TICK_HZ;
            dt = (fixed + per_tick * n as f32).max(vsync_interval);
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
            let (ticks, time) = ticks_and_secs_in_second_half(fixed, per_tick, 2000);
            let frames = 1000.0;
            assert!(ticks as f32 <= frames * 1.02, "{per_tick}: {ticks} 刻み");
            assert!(time / frames < (fixed + per_tick) * 1.02, "{per_tick}");
        }
    }

    #[test]
    fn light_sim_keeps_wall_time() {
        let (ticks, time) = ticks_and_secs_in_second_half(0.008, 0.011, 2000);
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
