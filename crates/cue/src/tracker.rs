//! 描く操作の列から合図の列を作る。開始・終了・乾燥はその場で、動きと筆の色は間引いて出す。

use crate::{BrushTone, Cue, CueTool, DryAction, LayerInk};
use layers::{LayerStack, MAX_LAYERS};
use replay::Touch;
use tool::WetTool;

/// 動きを出す間隔(秒)。60Hz の刻みで2刻みに1回になるよう、1/30 より少し短くする
const MOVE_INTERVAL: f32 = 0.032;
/// 筆の様子を出す最短の間隔(秒)
const BRUSH_INTERVAL: f32 = 0.1;
/// 変わらなくても筆の様子を出し直す間隔(秒)。後から起動した受け手にも届くように
const BRUSH_REPEAT: f32 = 1.0;
/// 点を1つ打ったときの、塗った量(キャンバスの幅 = 1 の線の長さに換算)
const TAP_INK: f32 = 0.02;
/// これ以下の変化は同じとみなす
const BRUSH_EPS: f32 = 0.01;
/// speed = 1 とする速さ(キャンバスの幅 / 秒)
pub(crate) const FULL_SPEED: f32 = 1.5;
/// 速さの平滑化の時定数(秒)
const SPEED_TAU: f32 = 0.06;

/// 筆が触れている所。位置はテクセル座標
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub pos: [f32; 2],
    pub pressure: f32,
}

struct Stroke {
    tool: CueTool,
    at: Contact,
    secs: f32,
    distance: f32,
    /// 前の刻みから動いた距離
    moved: f32,
    speed: f32,
    since_move: f32,
}

pub struct CueTracker {
    /// キャンバスの幅と高さ(テクセル)
    canvas: [f32; 2],
    stroke: Option<Stroke>,
    tone: BrushTone,
    sent_tone: Option<BrushTone>,
    since_tone: f32,
    ink: LayerInk,
    /// 先頭が Stack、続けて下から Layer
    stack: Vec<Cue>,
    sent_stack: Vec<Cue>,
    since_stack: f32,
    out: Vec<Cue>,
}

impl CueTracker {
    pub fn new(canvas: [u32; 2]) -> Self {
        Self {
            canvas: canvas.map(|n| n.max(1) as f32),
            stroke: None,
            tone: BrushTone::default(),
            sent_tone: None,
            since_tone: 0.0,
            ink: LayerInk::default(),
            stack: Vec::new(),
            sent_stack: Vec::new(),
            since_stack: 0.0,
            out: Vec::new(),
        }
    }

    pub fn set_canvas(&mut self, canvas: [u32; 2]) {
        self.canvas = canvas.map(|n| n.max(1) as f32);
    }

    pub fn press(&mut self, tool: CueTool, at: Contact) {
        self.release();
        // 発音の音色が前の色にならないよう、色を先に出す
        self.flush_tone(0.0);
        let [x, y] = self.normalize(at.pos);
        self.out.push(Cue::StrokeBegin {
            tool,
            x,
            y,
            pressure: at.pressure.clamp(0.0, 1.0),
        });
        self.stain(tool, TAP_INK);
        self.stroke = Some(Stroke {
            tool,
            at,
            secs: 0.0,
            distance: 0.0,
            moved: 0.0,
            speed: 0.0,
            since_move: 0.0,
        });
    }

    pub fn moved(&mut self, at: Contact) {
        let width = self.canvas[0];
        if let Some(s) = &mut self.stroke {
            let d = (at.pos[0] - s.at.pos[0]).hypot(at.pos[1] - s.at.pos[1]) / width;
            s.moved += d;
            s.distance += d;
            s.at = at;
            let tool = s.tool;
            self.stain(tool, d);
        }
    }

    fn stain(&mut self, tool: CueTool, amount: f32) {
        if tool == CueTool::Paint
            && let Some(color) = self.tone.color
        {
            self.ink.paint(color, amount);
        }
    }

    /// 乾いた層の主な色の記録
    pub fn ink(&mut self) -> &mut LayerInk {
        &mut self.ink
    }

    /// 毎刻み、今の重なりを渡す
    pub fn set_stack(&mut self, stack: &LayerStack) {
        self.ink.fit(stack);
        self.stack.clear();
        self.stack.push(Cue::Stack {
            count: stack.len() as u8,
            base: stack.has_base(),
        });
        for (i, layer) in stack.layers().iter().enumerate().take(MAX_LAYERS) {
            self.stack.push(Cue::Layer {
                index: i as u8,
                color: self.ink.color(stack, i),
                strength: if layer.visible { layer.density } else { 0.0 },
            });
        }
    }

    /// 新しい受け手のために、筆と層の様子を次の刻みで出し直す
    pub fn resend(&mut self) {
        self.sent_tone = None;
        self.since_tone = BRUSH_REPEAT;
        self.since_stack = BRUSH_REPEAT;
    }

    /// 触れていなければ何もしない
    pub fn release(&mut self) {
        if let Some(s) = self.stroke.take() {
            self.out.push(Cue::StrokeEnd {
                secs: s.secs,
                distance: s.distance,
            });
        }
    }

    pub fn dry(&mut self, action: DryAction) {
        if action == DryAction::Bake {
            self.ink.bake();
            // 増えた層は間引かずに知らせる
            self.since_stack = BRUSH_REPEAT;
        }
        self.out.push(Cue::Dry { action });
    }

    pub fn set_tone(&mut self, tone: BrushTone) {
        self.tone = tone;
    }

    /// 記録の再生の1操作。`tone` は筆を下ろしたときの筆の様子
    pub fn follow(&mut self, touch: &Touch, tone: impl FnOnce() -> BrushTone) {
        match *touch {
            Touch::Down {
                tool,
                pos,
                pressure,
            } => {
                let tool = WetTool::ALL
                    .into_iter()
                    .find(|t| t.gpu_id() == tool)
                    .unwrap_or(WetTool::Paint);
                self.tone = tone();
                self.press(tool.into(), Contact { pos, pressure });
            }
            Touch::Move { pos, pressure } => self.moved(Contact { pos, pressure }),
            Touch::Up => self.release(),
        }
    }

    /// `dt` 秒進め、たまった合図を取り出す
    pub fn tick(&mut self, dt: f32) -> Vec<Cue> {
        let dt = dt.max(0.0);
        self.since_tone += dt;
        self.flush_tone(BRUSH_INTERVAL);
        self.since_stack += dt;
        let changed = self.stack != self.sent_stack && self.since_stack >= BRUSH_INTERVAL;
        if changed || self.since_stack >= BRUSH_REPEAT {
            self.out.extend_from_slice(&self.stack);
            self.sent_stack.clone_from(&self.stack);
            self.since_stack = 0.0;
        }
        let mut due = None;
        if let Some(s) = &mut self.stroke
            && dt > 0.0
        {
            let speed = (s.moved / dt / FULL_SPEED).min(1.0);
            s.speed += (speed - s.speed) * (1.0 - (-dt / SPEED_TAU).exp());
            s.moved = 0.0;
            s.secs += dt;
            s.since_move += dt;
            if s.since_move >= MOVE_INTERVAL {
                s.since_move = 0.0;
                due = Some((s.at, s.speed));
            }
        }
        if let Some((at, speed)) = due {
            let [x, y] = self.normalize(at.pos);
            self.out.push(Cue::StrokeMove {
                x,
                y,
                pressure: at.pressure.clamp(0.0, 1.0),
                speed,
            });
        }
        std::mem::take(&mut self.out)
    }

    fn flush_tone(&mut self, interval: f32) {
        let changed = self.sent_tone.is_none_or(|t| differs(&t, &self.tone));
        if changed && self.since_tone >= interval || self.since_tone >= BRUSH_REPEAT {
            self.out.push(Cue::Brush(self.tone));
            self.sent_tone = Some(self.tone);
            self.since_tone = 0.0;
        }
    }

    fn normalize(&self, pos: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| (pos[i] / self.canvas[i]).clamp(0.0, 1.0))
    }
}

fn differs(a: &BrushTone, b: &BrushTone) -> bool {
    let far = |x: f32, y: f32| (x - y).abs() > BRUSH_EPS;
    far(a.water, b.water)
        || match (a.color, b.color) {
            (Some(a), Some(b)) => far(a.h, b.h) || far(a.s, b.s) || far(a.v, b.v),
            (a, b) => a.is_some() != b.is_some(),
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Hsv;

    const DT: f32 = 1.0 / 60.0;

    fn at(x: f32, y: f32) -> Contact {
        Contact {
            pos: [x, y],
            pressure: 0.5,
        }
    }

    fn strokes(cues: &[Cue]) -> Vec<Cue> {
        cues.iter()
            .filter(|c| !matches!(c, Cue::Brush(_)))
            .copied()
            .collect()
    }

    #[test]
    fn tap_within_one_frame_is_a_whole_stroke() {
        let mut t = CueTracker::new([512, 1024]);
        t.press(CueTool::Paint, at(256.0, 256.0));
        t.release();
        let cues = strokes(&t.tick(DT));
        assert_eq!(cues.len(), 2);
        assert_eq!(
            cues[0],
            Cue::StrokeBegin {
                tool: CueTool::Paint,
                x: 0.5,
                y: 0.25,
                pressure: 0.5
            }
        );
        assert!(matches!(cues[1], Cue::StrokeEnd { .. }));
    }

    #[test]
    fn moves_are_thinned_to_30hz_and_continue_while_held_still() {
        let mut t = CueTracker::new([512, 512]);
        t.press(CueTool::Lift, at(0.0, 0.0));
        let moves = (0..60)
            .flat_map(|_| t.tick(DT))
            .filter(|c| matches!(c, Cue::StrokeMove { .. }))
            .count();
        assert_eq!(moves, 30);
    }

    #[test]
    fn speed_does_not_depend_on_canvas_size() {
        let speed = |size: u32| {
            let mut t = CueTracker::new([size, size]);
            t.press(CueTool::Paint, at(0.0, 0.0));
            let mut last = 0.0;
            for i in 1..=30 {
                t.moved(at(size as f32 * i as f32 / 60.0, 0.0));
                for c in t.tick(DT) {
                    if let Cue::StrokeMove { speed, .. } = c {
                        last = speed;
                    }
                }
            }
            last
        };
        assert!((speed(512) - speed(2048)).abs() < 1e-3);
        assert!((speed(512) - 1.0 / FULL_SPEED).abs() < 0.02);
    }

    #[test]
    fn a_dried_layer_is_announced_with_the_color_painted() {
        let mut t = CueTracker::new([512, 512]);
        let mut stack = LayerStack::default();
        let red = Hsv {
            h: 0.0,
            s: 1.0,
            v: 1.0,
        };
        t.set_tone(BrushTone {
            color: Some(red),
            water: 1.0,
        });
        t.press(CueTool::Paint, at(0.0, 0.0));
        t.release();
        for _ in 0..10 {
            t.set_stack(&stack);
            t.tick(DT);
        }
        t.dry(DryAction::Bake);
        stack
            .push_dried(pigment::Palette::default_palette())
            .unwrap();
        t.set_stack(&stack);
        let cues = t.tick(DT);
        let layer = |strength| Cue::Layer {
            index: 0,
            color: Some(red),
            strength,
        };
        assert!(cues.contains(&Cue::Stack {
            count: 1,
            base: false
        }));
        assert!(cues.contains(&layer(1.0)));
        stack.set_visible(0, false);
        let later: Vec<Cue> = (0..10)
            .flat_map(|_| {
                t.set_stack(&stack);
                t.tick(DT)
            })
            .collect();
        assert!(later.contains(&layer(0.0)));
    }

    #[test]
    fn tone_comes_before_the_stroke_and_repeats() {
        let mut t = CueTracker::new([512, 512]);
        t.tick(DT);
        let red = BrushTone {
            color: Some(Hsv {
                h: 0.0,
                s: 1.0,
                v: 1.0,
            }),
            water: 1.0,
        };
        t.set_tone(red);
        t.press(CueTool::Paint, at(0.0, 0.0));
        let cues = t.tick(DT);
        assert_eq!(cues[0], Cue::Brush(red));
        assert!(matches!(cues[1], Cue::StrokeBegin { .. }));
        let repeats = (0..180)
            .flat_map(|_| t.tick(DT))
            .filter(|c| matches!(c, Cue::Brush(_)))
            .count();
        assert!((2..=3).contains(&repeats), "{repeats}");
    }
}
