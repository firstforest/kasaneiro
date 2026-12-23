use brush::load::BrushFrame;
use cue::{BrushTone, Cue, CueTracker, DryAction};
use params::SimParams;
use replay::{Player, StoredRecording};
use std::path::Path;

const TICK: f32 = 1.0 / 60.0;

/// ストローク記録を、かさねいろで再生したときと同じ合図の列にする。最後に「乾かす」を足す
pub struct Performance {
    player: Player,
    palette: pigment::Palette,
    tracker: CueTracker,
    params: SimParams,
    finished: bool,
}

impl Performance {
    /// `name` は assets/strokes/ の名前か、JSON ファイルのパス
    pub fn load(name: &str, canvas: [u32; 2]) -> Result<Self, String> {
        let path = Path::new(name);
        let stored = if path.is_file() {
            let bytes = std::fs::read(path).map_err(|e| format!("{name} を読めません: {e}"))?;
            serde_json::from_slice(&bytes).map_err(|e| format!("{name} を読めません: {e}"))?
        } else {
            store::strokes::load(name)?
        };
        Ok(Self::new(stored, canvas))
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
            player: Player::new(recording),
            palette,
            tracker: CueTracker::new(canvas),
            params: SimParams::default(),
            finished: false,
        }
    }

    /// 1刻み(1/60 秒)進める。終わっていれば None
    pub fn tick(&mut self) -> Option<Vec<Cue>> {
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
                BrushTone::of(&load, &self.palette)
            });
        }
        if !more {
            self.tracker.dry(DryAction::Bake);
            self.finished = true;
        }
        Some(self.tracker.tick(TICK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_recording_becomes_matched_strokes() {
        let mut p = Performance::load("two-color-adjacent", [512, 512]).unwrap();
        let mut cues = Vec::new();
        while let Some(c) = p.tick() {
            cues.extend(c);
        }
        let count = |f: fn(&Cue) -> bool| cues.iter().filter(|c| f(c)).count();
        let begins = count(|c| matches!(c, Cue::StrokeBegin { .. }));
        assert!(begins >= 2);
        assert_eq!(begins, count(|c| matches!(c, Cue::StrokeEnd { .. })));
        assert!(count(|c| matches!(c, Cue::Brush(t) if t.color.is_some())) >= 2);
        assert!(matches!(cues.last(), Some(Cue::Dry { .. })));
    }
}
