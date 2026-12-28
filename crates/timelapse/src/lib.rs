//! 制作過程の記録のどのステップで動画のコマを撮るか

pub const FPS: u32 = 30;
pub const HOLD_SECS: u32 = 2;
pub const LENGTHS_SECS: [u32; 4] = [30, 60, 120, 300];
pub const SPEEDS: [u32; 5] = [2, 4, 6, 8, 10];

const STEPS_PER_SEC: u64 = 60;
/// コマの間隔は 1/256 ステップ単位で持つ。1ステップ単位に丸めると、選んだ長さより何割も短くなることがある
const STEP: u64 = 256;
const REAL_TIME_STRIDE: u64 = STEPS_PER_SEC * STEP / FPS as u64;
/// 待ち1回に使うコマ数の上限(0.5 秒)
const WAIT_SHOTS: u64 = FPS as u64 / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    LengthSecs(u32),
    Speed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working,
    Waiting,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    activity: Activity,
    steps: u64,
}

impl Span {
    fn shown(self, stride: u64, shorten_waits: bool) -> u64 {
        if shorten_waits && self.activity == Activity::Waiting {
            (self.steps * STEP).min(WAIT_SHOTS * stride)
        } else {
            self.steps * STEP
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Outline {
    spans: Vec<Span>,
}

impl Outline {
    pub fn push(&mut self, activity: Activity, steps: u64) {
        match self.spans.last_mut() {
            Some(last) if last.activity == activity => last.steps += steps,
            _ => self.spans.push(Span { activity, steps }),
        }
    }

    /// 絵が一度に変わる操作。前後の待ちを1回にまとめない
    pub fn mark_change(&mut self) {
        self.push(Activity::Working, 0);
    }

    pub fn steps(&self) -> u64 {
        self.spans.iter().map(|s| s.steps).sum()
    }

    pub fn secs(&self) -> u64 {
        self.steps() / STEPS_PER_SEC
    }

    pub fn plan(&self, pace: Pace, shorten_waits: bool) -> Plan {
        let stride = match pace {
            Pace::Speed(times) => REAL_TIME_STRIDE * u64::from(times.max(1)),
            Pace::LengthSecs(secs) => {
                let drawing_secs = secs.saturating_sub(HOLD_SECS).max(1);
                // 始めの絵の1コマは、記録を進める前に撮る
                self.stride_to_fit(u64::from(drawing_secs * FPS - 1), shorten_waits)
            }
        };
        Plan {
            stride,
            spans: self
                .spans
                .iter()
                .filter(|s| s.steps > 0)
                .map(|s| (s.steps, s.shown(stride, shorten_waits)))
                .collect(),
        }
    }

    /// 短い記録は等速より遅くしない
    fn stride_to_fit(&self, shots: u64, shorten_waits: bool) -> u64 {
        let fits = |stride: u64| {
            let shown: u64 = self
                .spans
                .iter()
                .map(|s| s.shown(stride, shorten_waits))
                .sum();
            shown <= shots * stride
        };
        let (mut low, mut high) = (
            REAL_TIME_STRIDE,
            (self.steps() * STEP).max(REAL_TIME_STRIDE),
        );
        while low < high {
            let middle = low.midpoint(high);
            if fits(middle) {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }
}

#[derive(Clone, Debug)]
pub struct Plan {
    stride: u64,
    /// (記録のステップ数, 動画で見せる長さ(1/256 ステップ単位))
    spans: Vec<(u64, u64)>,
}

impl Plan {
    pub fn video_secs(&self) -> u64 {
        let shown: u64 = self.spans.iter().map(|(_, shown)| shown).sum();
        (shown / self.stride).div_ceil(u64::from(FPS)) + u64::from(HOLD_SECS)
    }

    pub fn into_shutter(self) -> Shutter {
        Shutter {
            plan: self,
            span: 0,
            in_span: 0,
            shown_before: 0,
            shots: 0,
        }
    }
}

pub struct Shutter {
    plan: Plan,
    span: usize,
    in_span: u64,
    shown_before: u64,
    shots: u64,
}

impl Shutter {
    /// 記録を `steps` 進めた所で撮るコマ数。一度に何ステップも進むと2コマ以上になる
    pub fn advance(&mut self, steps: u64) -> u64 {
        self.in_span += steps;
        while let Some(&(length, shown)) = self.plan.spans.get(self.span)
            && self.in_span >= length
        {
            self.in_span -= length;
            self.shown_before += shown;
            self.span += 1;
        }
        let in_span = self
            .plan
            .spans
            .get(self.span)
            .map_or(0, |(length, shown)| self.in_span * shown / length);
        let due = (self.shown_before + in_span) / self.plan.stride;
        let shots = due - self.shots;
        self.shots = due;
        shots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60 * STEPS_PER_SEC;

    fn stroke_wait_stroke(wait: u64) -> Outline {
        let mut outline = Outline::default();
        outline.push(Activity::Working, MINUTE);
        outline.push(Activity::Waiting, wait);
        outline.push(Activity::Working, MINUTE);
        outline
    }

    fn shot_steps(outline: &Outline, pace: Pace, shorten_waits: bool) -> Vec<u64> {
        let mut shutter = outline.plan(pace, shorten_waits).into_shutter();
        (1..=outline.steps())
            .filter(|_| shutter.advance(1) > 0)
            .collect()
    }

    #[test]
    fn speed_takes_shots_evenly() {
        let outline = stroke_wait_stroke(MINUTE);
        for (times, secs) in [(2, 90), (10, 18)] {
            let shots = shot_steps(&outline, Pace::Speed(times), false);
            assert_eq!(shots.len() as u64, secs * u64::from(FPS));
            let plan = outline.plan(Pace::Speed(times), false);
            assert_eq!(plan.video_secs(), secs + u64::from(HOLD_SECS));
        }
    }

    #[test]
    fn long_wait_becomes_half_a_second_without_skipping() {
        let outline = stroke_wait_stroke(10 * MINUTE);
        let shots = shot_steps(&outline, Pace::Speed(4), true);
        let waiting: Vec<u64> = shots
            .iter()
            .copied()
            .filter(|s| (MINUTE + 1..=11 * MINUTE).contains(s))
            .collect();
        assert_eq!(waiting.len() as u64, WAIT_SHOTS);
        assert!(
            waiting
                .windows(2)
                .all(|w| w[1] - w[0] == 10 * MINUTE / WAIT_SHOTS)
        );
        let working = shots.len() - waiting.len();
        assert_eq!(working as u64, 2 * MINUTE * STEP / (4 * REAL_TIME_STRIDE));
    }

    #[test]
    fn short_wait_keeps_the_pace() {
        let outline = stroke_wait_stroke(STEPS_PER_SEC);
        let pace = Pace::Speed(4);
        assert_eq!(
            shot_steps(&outline, pace, true),
            shot_steps(&outline, pace, false)
        );
    }

    #[test]
    fn length_is_kept_and_spent_on_working_when_waits_are_shortened() {
        let outline = stroke_wait_stroke(10 * MINUTE);
        let pace = Pace::LengthSecs(30);
        let even = shot_steps(&outline, pace, false);
        let shortened = shot_steps(&outline, pace, true);
        let limit = (30 - HOLD_SECS) as usize * FPS as usize - 1;
        assert_eq!(outline.plan(pace, true).video_secs(), 30);
        assert!((limit - 5..=limit).contains(&even.len()));
        assert!((limit - 5..=limit).contains(&shortened.len()));
        let working = |shots: &[u64]| shots.iter().filter(|s| **s <= MINUTE).count();
        assert!(working(&shortened) > 4 * working(&even));
    }

    #[test]
    fn short_recording_is_not_slowed_down() {
        let mut outline = Outline::default();
        outline.push(Activity::Working, 10 * STEPS_PER_SEC);
        let shots = shot_steps(&outline, Pace::LengthSecs(60), true);
        assert_eq!(shots.len(), 10 * FPS as usize);
    }

    #[test]
    fn change_in_the_middle_splits_the_wait() {
        let mut outline = Outline::default();
        outline.push(Activity::Waiting, MINUTE);
        outline.mark_change();
        outline.push(Activity::Waiting, MINUTE);
        let shots = shot_steps(&outline, Pace::Speed(2), true);
        assert_eq!(shots.len() as u64, 2 * WAIT_SHOTS);
    }

    #[test]
    fn frames_with_many_steps_do_not_shorten_the_video() {
        let mut outline = Outline::default();
        outline.push(Activity::Working, 40 * STEPS_PER_SEC);
        let mut shutter = outline.plan(Pace::LengthSecs(60), true).into_shutter();
        let shots: u64 = (0..10 * STEPS_PER_SEC).map(|_| shutter.advance(4)).sum();
        assert_eq!(shots, 40 * u64::from(FPS));
    }

    #[test]
    fn empty_recording_has_no_shots() {
        let outline = Outline::default();
        assert_eq!(shot_steps(&outline, Pace::LengthSecs(30), true).len(), 0);
        let plan = outline.plan(Pace::Speed(2), true);
        assert_eq!(plan.video_secs(), u64::from(HOLD_SECS));
    }
}
