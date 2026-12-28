use std::ops::RangeInclusive;

pub const MINUTES: RangeInclusive<u32> = 1..=180;
pub const DEFAULT_MINUTES: u32 = 15;

const LAST_STRETCH_SECS: i64 = 60;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Run {
    Ready,
    Running { zero_elapsed_at: f64 },
    Paused { elapsed: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Calm,
    LastStretch,
    Over,
}

/// `now` は秒。同じ時計の値を渡し続ける
#[derive(Clone, Copy, Debug)]
pub struct Countdown {
    minutes: u32,
    run: Run,
}

impl Countdown {
    pub fn new(minutes: u32) -> Self {
        Self {
            minutes: clamp_minutes(minutes),
            run: Run::Ready,
        }
    }

    pub fn minutes(&self) -> u32 {
        self.minutes
    }

    pub fn set_minutes(&mut self, minutes: u32) {
        if self.run == Run::Ready {
            self.minutes = clamp_minutes(minutes);
        }
    }

    pub fn phase(&self) -> Phase {
        match self.run {
            Run::Ready => Phase::Ready,
            Run::Running { .. } => Phase::Running,
            Run::Paused { .. } => Phase::Paused,
        }
    }

    pub fn start(&mut self, now: f64) {
        self.run = Run::Running {
            zero_elapsed_at: now - self.elapsed(now),
        };
    }

    pub fn pause(&mut self, now: f64) {
        if self.phase() == Phase::Running {
            self.run = Run::Paused {
                elapsed: self.elapsed(now),
            };
        }
    }

    pub fn reset(&mut self) {
        self.run = Run::Ready;
    }

    pub fn urgency(&self, now: f64) -> Urgency {
        match self.remaining_secs(now) {
            ..=0 => Urgency::Over,
            1..=LAST_STRETCH_SECS => Urgency::LastStretch,
            _ => Urgency::Calm,
        }
    }

    /// 時間を過ぎた分は「+0:12」
    pub fn label(&self, now: f64) -> String {
        let left = self.remaining_secs(now);
        let sign = if left < 0 { "+" } else { "" };
        let secs = left.abs();
        format!("{sign}{}:{:02}", secs / 60, secs % 60)
    }

    fn elapsed(&self, now: f64) -> f64 {
        match self.run {
            Run::Ready => 0.0,
            Run::Running { zero_elapsed_at } => now - zero_elapsed_at,
            Run::Paused { elapsed } => elapsed,
        }
    }

    fn remaining_secs(&self, now: f64) -> i64 {
        (f64::from(self.minutes) * 60.0 - self.elapsed(now)).ceil() as i64
    }
}

fn clamp_minutes(minutes: u32) -> u32 {
    minutes.clamp(*MINUTES.start(), *MINUTES.end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_down_then_shows_overtime() {
        let mut timer = Countdown::new(15);
        timer.start(100.0);
        for (elapsed, label, urgency) in [
            (0.0, "15:00", Urgency::Calm),
            (0.5, "15:00", Urgency::Calm),
            (1.0, "14:59", Urgency::Calm),
            (839.0, "1:01", Urgency::Calm),
            (840.0, "1:00", Urgency::LastStretch),
            (899.5, "0:01", Urgency::LastStretch),
            (900.0, "0:00", Urgency::Over),
            (900.5, "0:00", Urgency::Over),
            (972.0, "+1:12", Urgency::Over),
        ] {
            let now = 100.0 + elapsed;
            assert_eq!(timer.label(now), label, "{elapsed} 秒後");
            assert_eq!(timer.urgency(now), urgency, "{elapsed} 秒後");
        }
    }

    #[test]
    fn paused_time_is_not_counted() {
        let mut timer = Countdown::new(15);
        timer.start(0.0);
        timer.pause(60.0);
        assert_eq!(timer.label(500.0), "14:00");
        timer.start(500.0);
        assert_eq!(timer.label(510.0), "13:50");
    }

    #[test]
    fn reset_returns_to_full_time() {
        let mut timer = Countdown::new(5);
        timer.start(0.0);
        timer.reset();
        assert_eq!(timer.phase(), Phase::Ready);
        timer.start(200.0);
        assert_eq!(timer.label(200.0), "5:00");
    }

    #[test]
    fn minutes_stay_in_range_and_fixed_while_counting() {
        assert_eq!(Countdown::new(0).minutes(), 1);
        let mut timer = Countdown::new(999);
        assert_eq!(timer.minutes(), 180);
        timer.set_minutes(20);
        timer.start(0.0);
        timer.set_minutes(30);
        assert_eq!(timer.minutes(), 20);
    }
}
