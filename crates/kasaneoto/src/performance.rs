use brush::load::BrushFrame;
use cue::{Cue, DryAction};
use cue_track::{CueTracker, brush_tone};
use layers::LayerStack;
use params::SimParams;
use replay::{Player, Recording, StoredRecording};
use std::path::Path;

const TICK: f32 = 1.0 / 60.0;

/// ストローク記録を、かさねいろで再生したときと同じ合図の列にする。最後に乾かして層を1枚積む
pub(crate) struct Performance {
    recording: Recording,
    player: Player,
    palette: pigment::Palette,
    tracker: CueTracker,
    stack: LayerStack,
    params: SimParams,
    finished: bool,
}

impl Performance {
    /// `name` は assets/strokes/ の名前か、JSON ファイルのパス
    /// `layers` = 始めから積んである乾いた層の数
    pub(crate) fn load(name: &str, canvas: [u32; 2], layers: usize) -> Result<Self, String> {
        let path = Path::new(name);
        let stored = if path.is_file() {
            let bytes = std::fs::read(path).map_err(|e| format!("{name} を読めません: {e}"))?;
            serde_json::from_slice(&bytes).map_err(|e| format!("{name} を読めません: {e}"))?
        } else {
            store::strokes::load(name)?
        };
        let mut out = Self::new(stored, canvas);
        for _ in 0..layers {
            out.stack.push_dried(out.palette.clone())?;
        }
        out.tracker.set_stack(&out.stack);
        out.tracker.resend();
        Ok(out)
    }

    fn new(stored: StoredRecording, canvas: [u32; 2]) -> Self {
        let StoredRecording {
            mut recording,
            palette,
        } = stored;
        // 描き始めるまでの待ちは飛ばす
        let points = || recording.strokes.iter().flat_map(|s| &s.points);
        let first = points().map(|p| p.frame).min().unwrap_or(0);
        for p in recording.strokes.iter_mut().flat_map(|s| &mut s.points) {
            p.frame -= first;
        }
        Self {
            player: Player::new(recording.clone()),
            recording,
            palette,
            tracker: CueTracker::new(canvas),
            stack: LayerStack::default(),
            params: SimParams::default(),
            finished: false,
        }
    }

    /// 積んだ層を残して、記録の頭からやり直す。満杯なら下の半分を下地に統合する
    pub(crate) fn restart(&mut self) -> Result<(), String> {
        if self.stack.is_full() {
            let half = self.stack.len() / 2;
            let above = &self.stack.layers()[half..];
            let kept: Vec<usize> = above.iter().map(|l| l.slot as usize).collect();
            self.stack.merge_into_base(half)?;
            self.tracker.ink().keep(&kept);
        }
        self.player = Player::new(self.recording.clone());
        self.finished = false;
        Ok(())
    }

    /// 1刻み(1/60 秒)進める。終わっていれば None
    pub(crate) fn tick(&mut self) -> Option<Vec<Cue>> {
        if self.finished {
            return None;
        }
        let more = self.player.advance(
            &mut self.params,
            &mut Vec::new(),
            &mut BrushFrame::default(),
        );
        for touch in self.player.touches() {
            self.tracker.follow(touch, || {
                let load = self.player.brush_load().unwrap_or_default();
                brush_tone(&load, &self.palette)
            });
        }
        if !more {
            if self.stack.push_dried(self.palette.clone()).is_ok() {
                self.tracker.dry(DryAction::Bake);
            }
            self.finished = true;
        }
        self.tracker.set_stack(&self.stack);
        Some(self.tracker.tick(TICK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_recording_becomes_matched_strokes() {
        let mut p = Performance::load("two-color-adjacent", [512, 512], 0).unwrap();
        let mut cues = Vec::new();
        while let Some(c) = p.tick() {
            cues.extend(c);
        }
        let count = |f: fn(&Cue) -> bool| cues.iter().filter(|c| f(c)).count();
        let begins = count(|c| matches!(c, Cue::StrokeBegin { .. }));
        assert!(begins >= 2);
        assert_eq!(begins, count(|c| matches!(c, Cue::StrokeEnd { .. })));
        assert!(count(|c| matches!(c, Cue::Brush(t) if t.color.is_some())) >= 2);
        assert_eq!(count(|c| matches!(c, Cue::Dry { .. })), 1);
    }

    #[test]
    fn each_round_piles_up_a_layer_and_a_full_stack_sinks_into_the_base() {
        let mut p = Performance::load("two-color-adjacent", [512, 512], 7).unwrap();
        let mut last = || {
            let mut stack = None;
            while let Some(cues) = p.tick() {
                for c in cues {
                    if let Cue::Stack { count, base } = c {
                        stack = Some((count, base));
                    }
                }
            }
            p.restart().unwrap();
            stack.unwrap()
        };
        assert_eq!(last(), (8, false));
        assert_eq!(last(), (5, true));
    }
}
