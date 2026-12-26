//! ストローク記録・再生モデル。記録するのは splat 列ではなく生のポインタ入力で、
//! 再生時に補間を通し直すのでパラメータを変えて同じストロークを再描画できる。

use brush::Splat;
use brush::WetStroke;
use brush::load::{BrushFrame, BrushLoad};
use params::SimParams;
use pigment::Palette;
use serde::{Deserialize, Serialize};
use tool::WetTool;

/// テクセル座標。`frame` は記録開始からの刻み番号([`crate::clock::SimClock`])
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimedPoint {
    pub frame: u32,
    pub pos: [f32; 2],
    pub pressure: f32,
}

/// tool は [`WetTool::gpu_id`]、load は筆を下ろした時点の筆の中身。
/// load の無い記録は channel の色を標準の1回分含んだ筆で再生する
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordedStroke {
    pub channel: u32,
    pub tool: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<BrushLoad>,
    pub points: Vec<TimedPoint>,
}

impl RecordedStroke {
    pub fn brush_load(&self) -> BrushLoad {
        self.load
            .unwrap_or_else(|| BrushLoad::standard(self.channel))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Recording {
    pub strokes: Vec<RecordedStroke>,
}

impl Recording {
    pub fn is_empty(&self) -> bool {
        self.strokes.iter().all(|s| s.points.is_empty())
    }
}

#[derive(Default)]
pub struct Recorder {
    recording: Recording,
    frame: u32,
    in_stroke: bool,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            recording: Recording::default(),
            frame: 0,
            in_stroke: false,
        }
    }

    /// ストローク間の「待ち」も再現するため無入力でも毎刻み呼ぶ
    pub fn tick(&mut self) {
        self.frame += 1;
    }

    pub fn begin_stroke(&mut self, channel: u32, tool: u32, load: Option<BrushLoad>) {
        self.recording.strokes.push(RecordedStroke {
            channel,
            tool,
            load,
            points: Vec::new(),
        });
        self.in_stroke = true;
    }

    pub fn add_point(&mut self, pos: [f32; 2], pressure: f32) {
        if !self.in_stroke {
            // ドラッグ開始イベントを取りこぼした場合の保険
            self.begin_stroke(0, 0, None);
        }
        if let Some(stroke) = self.recording.strokes.last_mut() {
            stroke.points.push(TimedPoint {
                frame: self.frame,
                pos,
                pressure,
            });
        }
    }

    pub fn end_stroke(&mut self) {
        self.in_stroke = false;
    }

    pub fn finish(self) -> Recording {
        self.recording
    }
}

/// 再生が1刻みの間に行った操作。`tool` は [`WetTool::gpu_id`]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    Down {
        tool: u32,
        pos: [f32; 2],
        pressure: f32,
    },
    Move {
        pos: [f32; 2],
        pressure: f32,
    },
    Up,
}

pub struct Player {
    recording: Recording,
    frame: u32,
    stroke_idx: usize,
    point_idx: usize,
    stroke: WetStroke,
    in_stroke: bool,
    touches: Vec<Touch>,
    /// 最後に筆を下ろしたストローク
    last_stroke: Option<usize>,
}

impl Player {
    pub fn new(recording: Recording) -> Self {
        Self {
            recording,
            frame: 0,
            stroke_idx: 0,
            point_idx: 0,
            stroke: WetStroke::default(),
            in_stroke: false,
            touches: Vec::new(),
            last_stroke: None,
        }
    }

    /// 直前の [`Self::advance`] で行った操作
    pub fn touches(&self) -> &[Touch] {
        &self.touches
    }

    /// 最後に筆を下ろしたストロークの、下ろした時点の筆の中身
    pub fn brush_load(&self) -> Option<BrushLoad> {
        self.last_stroke
            .map(|i| self.recording.strokes[i].brush_load())
    }

    /// 1刻み分を再生して splat を out に積む。再生し終えたら false。
    /// 顔料スロットとツールは記録値で params を上書きする。UI 側が毎フレーム params.tool を
    /// 選択中ツールで書き直すため、ストローク中は毎刻み書き直す。
    pub fn advance(
        &mut self,
        params: &mut SimParams,
        out: &mut Vec<Splat>,
        brush: &mut BrushFrame,
    ) -> bool {
        self.touches.clear();
        if self.in_stroke
            && let Some(stroke) = self.recording.strokes.get(self.stroke_idx)
        {
            params.brush_channel = stroke.channel;
            params.tool = stroke.tool;
        }
        while self.stroke_idx < self.recording.strokes.len() {
            let stroke = &self.recording.strokes[self.stroke_idx];
            let Some(point) = stroke.points.get(self.point_idx) else {
                if self.in_stroke {
                    self.stroke.end();
                    self.in_stroke = false;
                    self.touches.push(Touch::Up);
                }
                self.stroke_idx += 1;
                self.point_idx = 0;
                continue;
            };
            if point.frame > self.frame {
                break;
            }
            if !self.in_stroke {
                self.stroke.begin();
                self.in_stroke = true;
                self.last_stroke = Some(self.stroke_idx);
                self.touches.push(Touch::Down {
                    tool: stroke.tool,
                    pos: point.pos,
                    pressure: point.pressure,
                });
                params.brush_channel = stroke.channel;
                params.tool = stroke.tool;
                if stroke.tool == WetTool::Paint.gpu_id() {
                    brush.set_load(stroke.brush_load());
                }
            }
            self.touches.push(Touch::Move {
                pos: point.pos,
                pressure: point.pressure,
            });
            let paint = stroke.tool == WetTool::Paint.gpu_id();
            self.stroke.push(
                point.pos,
                point.pressure,
                params,
                paint.then_some(&mut *brush),
                out,
            );
            self.point_idx += 1;
        }
        self.frame += 1;
        self.stroke_idx < self.recording.strokes.len()
    }
}

/// ファイルに保存するストローク記録。再生は常に記録時のパレットへ切り替える
/// (スロット番号だけだと、後から顔料を編集したとき色が変わる)。
/// `#[serde(flatten)]` により JSON は `{"strokes":[...],"palette":{...}}`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredRecording {
    #[serde(flatten)]
    pub recording: Recording,
    pub palette: Palette,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_then_replay() {
        let mut recorder = Recorder::new();
        recorder.begin_stroke(2, 1, None);
        recorder.add_point([10.0, 10.0], 1.0);
        recorder.tick();
        recorder.add_point([20.0, 10.0], 1.0);
        recorder.end_stroke();
        let recording = recorder.finish();

        let mut player = Player::new(recording);
        let mut params = SimParams::default();
        let mut out = Vec::new();

        assert!(player.advance(&mut params, &mut out, &mut BrushFrame::default()));
        assert_eq!(params.brush_channel, 2);
        assert_eq!(params.tool, 1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pos, [10.0, 10.0]);

        out.clear();
        player.advance(&mut params, &mut out, &mut BrushFrame::default());
        assert!(!out.is_empty());
        assert_eq!(out.last().unwrap().pos, [20.0, 10.0]);
        assert!(!player.advance(&mut params, &mut out, &mut BrushFrame::default()));
    }

    #[test]
    fn replay_makes_same_splats_as_live_stroke() {
        let points = [
            ([10.0, 10.0], 0.2),
            ([42.0, 15.0], 0.9),
            ([43.0, 15.0], 0.9),
            ([90.0, 70.0], 0.4),
        ];
        let params = SimParams::default();
        let load = BrushLoad::standard(1);
        for tool in [WetTool::Paint, WetTool::Lift] {
            let mut recorder = Recorder::new();
            recorder.begin_stroke(1, tool.gpu_id(), Some(load));
            let mut live = WetStroke::default();
            let mut live_brush = BrushFrame::default();
            live_brush.set_load(load);
            let mut drawn = Vec::new();
            for (pos, pressure) in points {
                recorder.add_point(pos, pressure);
                recorder.tick();
                let brush = (tool == WetTool::Paint).then_some(&mut live_brush);
                live.push(pos, pressure, &params, brush, &mut drawn);
            }
            recorder.end_stroke();

            let mut player = Player::new(recorder.finish());
            let mut replayed = Vec::new();
            let mut replay_brush = BrushFrame::default();
            while player.advance(&mut params.clone(), &mut replayed, &mut replay_brush) {}
            assert!(drawn.len() > points.len());
            assert_eq!(format!("{replayed:?}"), format!("{drawn:?}"));
        }
    }

    #[test]
    fn replay_keeps_recorded_tool_every_frame() {
        let mut recorder = Recorder::new();
        recorder.begin_stroke(2, 1, None);
        recorder.add_point([10.0, 10.0], 1.0);
        recorder.tick();
        recorder.add_point([20.0, 10.0], 1.0);
        recorder.tick();
        recorder.add_point([30.0, 10.0], 1.0);
        recorder.end_stroke();
        let mut player = Player::new(recorder.finish());
        let mut params = SimParams::default();
        let mut out = Vec::new();

        player.advance(&mut params, &mut out, &mut BrushFrame::default());
        for _ in 0..2 {
            // UI が advance より先に上書きする
            params.tool = 0;
            params.brush_channel = 0;
            out.clear();
            player.advance(&mut params, &mut out, &mut BrushFrame::default());
            assert!(!out.is_empty());
            assert_eq!(params.tool, 1);
            assert_eq!(params.brush_channel, 2);
        }
    }

    #[test]
    fn replay_paints_with_recorded_load() {
        let mut loaded = BrushLoad::standard(1);
        loaded.take_pigment(3, 1.0);
        let mut recorder = Recorder::new();
        recorder.begin_stroke(1, 0, Some(loaded));
        recorder.add_point([10.0, 10.0], 1.0);
        recorder.end_stroke();
        recorder.tick();
        recorder.begin_stroke(2, 0, None);
        recorder.add_point([30.0, 10.0], 1.0);
        recorder.end_stroke();
        let mut player = Player::new(recorder.finish());
        let mut params = SimParams::default();
        let mut out = Vec::new();
        let mut brush = BrushFrame::default();
        player.advance(&mut params, &mut out, &mut brush);
        assert_eq!(brush.set, Some(loaded));
        let mut brush = BrushFrame::default();
        player.advance(&mut params, &mut out, &mut brush);
        assert_eq!(brush.set, Some(BrushLoad::standard(2)));
    }

    #[test]
    fn replay_other_tools_keep_brush() {
        let mut recorder = Recorder::new();
        recorder.begin_stroke(0, 1, None);
        recorder.add_point([10.0, 10.0], 1.0);
        recorder.end_stroke();
        let mut player = Player::new(recorder.finish());
        let mut brush = BrushFrame::default();
        player.advance(&mut SimParams::default(), &mut Vec::new(), &mut brush);
        assert_eq!(brush, BrushFrame::default());
    }

    #[test]
    fn stored_recording_roundtrip_with_palette() {
        let mut rec = Recording::default();
        rec.strokes.push(RecordedStroke {
            channel: 1,
            tool: 0,
            load: None,
            points: vec![TimedPoint {
                frame: 0,
                pos: [1.0, 2.0],
                pressure: 1.0,
            }],
        });
        let pal = pigment::Palette::default_palette();
        let stored = StoredRecording {
            recording: rec,
            palette: pal.clone(),
        };
        let json = serde_json::to_string(&stored).unwrap();
        let back: StoredRecording = serde_json::from_str(&json).unwrap();
        assert_eq!(back.palette, pal);
        assert_eq!(back.recording.strokes.len(), 1);
    }
}
