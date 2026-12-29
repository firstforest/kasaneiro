use std::ops::RangeInclusive;

/// 水のたまった所は満タンを超えるので、100% を選べると、まだ乾いていないのに着いたことになる
pub const TARGET_PERCENT: RangeInclusive<u32> = 0..=90;
pub const DEFAULT_TARGET_PERCENT: u32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterLevel {
    percent: u32,
}

impl Default for WaterLevel {
    fn default() -> Self {
        Self::from_percent(DEFAULT_TARGET_PERCENT)
    }
}

impl WaterLevel {
    pub fn from_percent(percent: u32) -> Self {
        Self {
            percent: percent.clamp(*TARGET_PERCENT.start(), *TARGET_PERCENT.end()),
        }
    }

    pub fn percent(self) -> u32 {
        self.percent
    }

    pub fn wetness(self) -> f32 {
        self.percent as f32 / 100.0
    }

    pub fn reached_by(self, highest_wetness: f32) -> bool {
        highest_wetness <= self.wetness()
    }
}

/// まだ着いていないのに、着いた値を見せないように切り上げる
pub fn shown_percent(wetness: f32) -> u32 {
    (wetness * 100.0).ceil() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reached_only_when_highest_water_is_at_or_below_target() {
        let target = WaterLevel::from_percent(40);
        assert!(!target.reached_by(0.41));
        assert!(target.reached_by(0.4));
        assert!(target.reached_by(0.0));
        assert!(WaterLevel::from_percent(0).reached_by(0.0));
    }

    #[test]
    fn full_paper_never_counts_as_reached() {
        assert!(!WaterLevel::from_percent(100).reached_by(1.0));
    }

    #[test]
    fn shown_percent_reaches_target_only_when_reached() {
        assert_eq!(shown_percent(0.401), 41);
        assert_eq!(shown_percent(0.0), 0);
    }
}
