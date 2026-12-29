use crate::MAX_TICKS_PER_FRAME;
use crate::water_level::WaterLevel;
use std::collections::VecDeque;

/// 1回分が長いほど、止めるボタンや筆を置くのが画面に届くのが遅れる
const BATCH_SECS: f64 = 1.0 / 30.0;

/// 終わるのを待ってから次を送ると、その間 GPU が遊ぶ
const MAX_BATCHES_IN_FLIGHT: usize = 3;

const MAX_GROWTH: f32 = 2.0;

/// 終わりは画面の更新のときにしか分からず、1回ごとの所要時間は揺れるので、ならして見る
const PACE_MEMORY: f64 = 0.7;

/// 決めた水位まで、計算できる限りの速さで進めるための刻み数を決める
#[derive(Clone, Debug)]
pub struct Rush {
    batch_steps: f32,
    in_flight: VecDeque<u32>,
    highest: Option<f32>,
    loss_per_step: f32,
    finished_steps: u32,
    last_finish_secs: Option<f64>,
    paced_steps: f64,
    paced_secs: f64,
}

impl Default for Rush {
    fn default() -> Self {
        Self {
            batch_steps: MAX_TICKS_PER_FRAME as f32,
            in_flight: VecDeque::new(),
            highest: None,
            loss_per_step: 0.0,
            finished_steps: 0,
            last_finish_secs: None,
            paced_steps: 0.0,
            paced_secs: 0.0,
        }
    }
}

impl Rush {
    pub fn has_room(&self) -> bool {
        self.in_flight.len() < MAX_BATCHES_IN_FLIGHT
    }

    pub fn sent(&mut self, steps: u32) {
        self.in_flight.push_back(steps);
    }

    /// `highest` は、いちばん前に送った分が終わった時点の値
    pub fn measured(&mut self, highest: f32) {
        let steps = self.in_flight.pop_front().unwrap_or(0);
        self.finished_steps += steps;
        if let Some(before) = self.highest.replace(highest)
            && steps > 0
        {
            self.loss_per_step = (before - highest) / steps as f32;
        }
    }

    pub fn next_ticks(
        &mut self,
        level: WaterLevel,
        evaporation_per_step: f32,
        steps_per_tick: u32,
        now_secs: f64,
    ) -> u32 {
        self.adjust_batch(now_secs);
        if !self.has_room() {
            return 0;
        }
        let Some(highest) = self.highest else {
            return MAX_TICKS_PER_FRAME;
        };
        let steps_per_tick = steps_per_tick.max(1);
        let batch = (self.batch_steps as u32 / steps_per_tick).max(1);
        let left = self.steps_left(highest - level.wetness(), evaporation_per_step);
        let in_flight: u32 = self.in_flight.iter().sum();
        let ticks_left = (left - in_flight as f32).max(0.0) / steps_per_tick as f32;
        let at_least = u32::from(in_flight == 0);
        batch.min((ticks_left as u32).max(at_least))
    }

    /// 流れや拡散で蒸発より速く下がることもあるので、直前に測った下がり方と比べて速いほうで見積もる
    fn steps_left(&self, to_lose: f32, evaporation_per_step: f32) -> f32 {
        let loss = self.loss_per_step.max(evaporation_per_step);
        if loss <= 0.0 {
            return f32::INFINITY;
        }
        to_lose.max(0.0) / loss
    }

    fn adjust_batch(&mut self, now_secs: f64) {
        let Some(last) = self.last_finish_secs else {
            self.last_finish_secs = Some(now_secs);
            return;
        };
        if self.finished_steps == 0 {
            return;
        }
        let steps = f64::from(std::mem::take(&mut self.finished_steps));
        self.last_finish_secs = Some(now_secs);
        self.paced_steps = self.paced_steps * PACE_MEMORY + steps;
        self.paced_secs = self.paced_secs * PACE_MEMORY + (now_secs - last).max(0.0);
        if self.paced_secs > 0.0 {
            let fits = (self.paced_steps / self.paced_secs * BATCH_SECS) as f32;
            self.batch_steps = fits.clamp(1.0, self.batch_steps * MAX_GROWTH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VSYNC_SECS: f64 = 1.0 / 60.0;
    const EVAPORATION: f32 = 0.00015 / 2.15;

    struct Outcome {
        steps: u32,
        secs: f64,
        highest: f32,
        longest_frame_secs: f64,
    }

    /// 送った順に1つずつ計算する GPU。詰まっている間は画面の更新も待たされる
    fn run(step_secs: f64, loss_at: impl Fn(f32) -> f32, level: WaterLevel) -> Outcome {
        let mut rush = Rush::default();
        let mut queue: VecDeque<(f64, f32)> = VecDeque::new();
        let (mut now, mut free_at, mut water) = (0.0_f64, 0.0_f64, 1.0_f32);
        let (mut steps, mut longest_frame_secs) = (0, 0.0_f64);
        for _ in 0..100_000 {
            while queue.front().is_some_and(|(done, _)| *done <= now) {
                let (_, highest) = queue.pop_front().unwrap();
                rush.measured(highest);
                if level.reached_by(highest) {
                    return Outcome {
                        steps,
                        secs: now,
                        highest: water,
                        longest_frame_secs,
                    };
                }
            }
            let ticks = rush.next_ticks(level, EVAPORATION, 1, now);
            if ticks > 0 {
                for _ in 0..ticks {
                    water = (water - loss_at(water)).max(0.0);
                }
                steps += ticks;
                free_at = free_at.max(now) + step_secs * f64::from(ticks);
                queue.push_back((free_at, water));
                rush.sent(ticks);
            }
            let presented = if queue.len() >= MAX_BATCHES_IN_FLIGHT {
                queue[0].0
            } else {
                now
            };
            let next = presented.max(now + VSYNC_SECS);
            longest_frame_secs = longest_frame_secs.max(next - now);
            now = next;
        }
        panic!("いつまでも着かない");
    }

    #[test]
    fn keeps_the_gpu_busy_whatever_its_speed() {
        for step_secs in [0.00005, 0.0002, 0.001, 0.005, 0.03] {
            let done = run(step_secs, |_| EVAPORATION, WaterLevel::from_percent(40));
            let computing = f64::from(done.steps) * step_secs;
            let (secs, to_find_the_pace) = (done.secs, 0.3);
            assert!(
                secs < computing * 1.1 + to_find_the_pace,
                "1ステップ {step_secs} 秒: 計算 {computing} 秒ぶんに {secs} 秒"
            );
        }
    }

    #[test]
    fn screen_keeps_updating_while_rushing() {
        for step_secs in [0.0002, 0.001, 0.005, 0.02] {
            let done = run(step_secs, |_| EVAPORATION, WaterLevel::from_percent(40));
            assert!(
                done.longest_frame_secs < 0.1,
                "1ステップ {step_secs} 秒: {}",
                done.longest_frame_secs
            );
        }
    }

    #[test]
    fn stops_just_below_the_level() {
        let level = WaterLevel::from_percent(40);
        let spreading = |water: f32| EVAPORATION * (1.0 + 8.0 * water);
        for step_secs in [0.00005, 0.001, 0.02] {
            for done in [
                run(step_secs, |_| EVAPORATION, level),
                run(step_secs, spreading, level),
            ] {
                assert!(
                    (0.39..=0.4).contains(&done.highest),
                    "1ステップ {step_secs} 秒: {}",
                    done.highest
                );
            }
        }
    }

    #[test]
    fn nothing_more_is_sent_while_batches_wait() {
        let mut rush = Rush::default();
        while rush.has_room() {
            rush.sent(4);
        }
        assert_eq!(
            rush.next_ticks(WaterLevel::default(), EVAPORATION, 1, 0.0),
            0
        );
    }

    #[test]
    fn paper_that_never_dries_keeps_going() {
        let mut rush = Rush::default();
        rush.sent(4);
        rush.measured(0.8);
        assert!(rush.next_ticks(WaterLevel::default(), 0.0, 1, 0.0) > 0);
    }
}
