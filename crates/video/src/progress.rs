use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// 書き出しの出だしは準備の時間が混ざり、見積もりが大きく外れる
const MIN_SECS_TO_ESTIMATE: f64 = 3.0;
const MIN_RATIO_TO_ESTIMATE: f64 = 0.01;

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU32,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn at(&self, total: u32) -> Stage {
        if self.cancel.load(Ordering::Relaxed) {
            return Stage::Cancelling;
        }
        Stage::at(self.done.load(Ordering::Relaxed), total)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    Drawing { ratio: f64 },
    Finishing,
    Cancelling,
}

impl Stage {
    fn at(done: u32, total: u32) -> Self {
        if done >= total {
            Stage::Finishing
        } else {
            Stage::Drawing {
                ratio: f64::from(done) / f64::from(total),
            }
        }
    }

    pub fn ratio(self) -> f64 {
        match self {
            Stage::Drawing { ratio } => ratio,
            Stage::Finishing => 1.0,
            Stage::Cancelling => 0.0,
        }
    }

    pub fn label(self, elapsed_secs: f64) -> String {
        format!("動画 {}", self.status(elapsed_secs))
    }

    pub fn status(self, elapsed_secs: f64) -> String {
        let ratio = match self {
            Stage::Drawing { ratio } => ratio,
            Stage::Finishing => return "仕上げ中…".to_owned(),
            Stage::Cancelling => return "取り消し中…".to_owned(),
        };
        let percent = (ratio * 100.0).floor();
        match remaining_secs(ratio, elapsed_secs) {
            Some(secs) => format!("{percent}% 残り約{}", rounded_up(secs)),
            None => format!("{percent}%"),
        }
    }
}

fn remaining_secs(ratio: f64, elapsed_secs: f64) -> Option<f64> {
    (elapsed_secs >= MIN_SECS_TO_ESTIMATE && ratio >= MIN_RATIO_TO_ESTIMATE)
        .then(|| elapsed_secs * (1.0 - ratio) / ratio)
}

/// 見積もりは揺れるので、細かい数字を出さない
fn rounded_up(secs: f64) -> String {
    let tens = (secs / 10.0).ceil().max(1.0) * 10.0;
    if tens < 60.0 {
        format!("{tens}秒")
    } else {
        format!("{}分", (secs / 60.0).ceil().max(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_time_follows_the_pace_so_far() {
        assert_eq!(Stage::at(25, 100).label(10.0), "動画 25% 残り約30秒");
        assert_eq!(Stage::at(25, 100).label(60.0), "動画 25% 残り約3分");
        assert_eq!(Stage::at(50, 100).label(55.0), "動画 50% 残り約1分");
        assert_eq!(Stage::at(999, 1000).label(60.0), "動画 99% 残り約10秒");
    }

    #[test]
    fn remaining_time_is_hidden_until_the_pace_is_known() {
        assert_eq!(Stage::at(0, 100).label(60.0), "動画 0%");
        assert_eq!(Stage::at(25, 100).label(2.9), "動画 25%");
        assert_eq!(Stage::at(25, 100).label(3.0), "動画 25% 残り約10秒");
        assert_eq!(Stage::at(9, 1000).label(60.0), "動画 0%");
        assert_eq!(Stage::at(10, 1000).label(60.0), "動画 1% 残り約99分");
    }

    #[test]
    fn drawing_all_steps_moves_on_to_finishing() {
        assert_eq!(Stage::at(100, 100).label(60.0), "動画 仕上げ中…");
        assert_eq!(Stage::at(101, 100), Stage::Finishing);
        assert_eq!(Stage::at(0, 0).ratio(), 1.0);
    }

    #[test]
    fn cancelling_is_shown_until_the_export_stops() {
        let progress = Progress::default();
        progress.done.store(25, Ordering::Relaxed);
        progress.cancel.store(true, Ordering::Relaxed);
        assert_eq!(progress.at(100).label(60.0), "動画 取り消し中…");
    }
}
