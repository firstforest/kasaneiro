use crate::{Picture, load_palette};
use brush::load::{BrushClock, BrushFrame, BrushLoad, CHUNK_MIN_SCALE, MAX_BRUSH_CHUNKS};
use brush::{Splat, WetStroke};
use canvas::CanvasSpec;
use cue::DryAction;
use gpu::{Frame, ViewUniform, wgpu};
use lineart::{LineLayer, LineStroke};
use params::SimParams;
use script::{Dip, Drying, Line, LineKind, Paint, Step, Stroke, TICKS_PER_SEC, wait_ticks};
use studio::{Event, GpuHandles, Settings, Studio};
use tool::{ActiveLayer, WetTool};
use work::WorkFile;

/// 完了を待たずに積み続けると、GPU が遅い環境でメモリが膨らむ
const TICKS_BETWEEN_GPU_WAITS: u32 = 30;

pub struct Performer {
    studio: Studio,
    device: wgpu::Device,
    brush_clock: BrushClock,
    ticks: u32,
}

impl Performer {
    pub fn new(gpu: GpuHandles, canvas: CanvasSpec) -> Result<Self, String> {
        let device = gpu.device.clone();
        let mut studio = Studio::new(gpu, Settings::default());
        if let Some(e) = studio.shader_error() {
            return Err(e.to_owned());
        }
        studio.recreate_canvas(canvas);
        studio.start_journal(false);
        Ok(Self {
            studio,
            device,
            brush_clock: BrushClock::default(),
            ticks: 0,
        })
    }

    pub fn studio(&self) -> &Studio {
        &self.studio
    }

    pub fn perform(&mut self, step: &Step) -> Result<(), String> {
        match step {
            Step::Palette(names) => self.studio.set_palette(load_palette(names)?),
            Step::Paint(paint) => self.paint(paint),
            Step::Lift(stroke) => self.wet_stroke(WetTool::Lift, stroke),
            Step::Erase(stroke) => self.wet_stroke(WetTool::Erase, stroke),
            Step::Absorb(stroke) => self.wet_stroke(WetTool::Absorb, stroke),
            Step::Line(line) => self.line(line),
            Step::Wait(secs) => {
                for _ in 0..wait_ticks(*secs) {
                    self.tick(Vec::new(), BrushFrame::default());
                }
            }
            Step::Dry(drying) => self.studio.dry(match drying {
                Drying::Bake => DryAction::Bake,
                Drying::Stop => DryAction::Stop,
                Drying::Rewet => DryAction::Rewet,
            }),
            Step::Picture(_) => {}
        }
        self.fail_if_refused()
    }

    pub fn picture(&mut self) -> Result<Picture, String> {
        self.show_latest();
        Ok(Picture {
            spec: self.studio.canvas_spec(),
            rgba: self.studio.begin_export_image()?.wait()?,
        })
    }

    pub fn work(&self) -> Result<WorkFile, String> {
        self.studio.begin_export_work().wait()
    }

    fn paint(&mut self, paint: &Paint) {
        let names = self.studio.palette().pigments.clone().map(|p| p.name);
        if let Some(dip) = paint.dip(&names) {
            self.studio.set_brush(dipped_brush(dip));
        }
        self.wet_stroke(WetTool::Paint, &paint.stroke());
    }

    fn wet_stroke(&mut self, tool: WetTool, stroke: &Stroke) {
        self.studio.select_layer(ActiveLayer::Wet);
        self.studio.edit_tools(|t| t.select_wet(tool));
        self.studio.params_mut().brush_radius = stroke.radius();
        let mut wet = WetStroke::default();
        let ticks = stroke.turns_per_tick().into_iter();
        for (i, (points, progress)) in ticks.zip(stroke.travel_fraction_per_tick()).enumerate() {
            let mut splats = Vec::new();
            for point in points {
                let (pos, pressure) = (point.pos(), point.pressure());
                if i == 0 {
                    self.studio.begin_stroke(pos, pressure);
                }
                self.studio.move_stroke(pos, pressure);
                wet.push(pos, pressure, self.studio.params(), None, &mut splats);
            }
            if tool == WetTool::Paint {
                self.paint_tick(splats, progress);
            } else {
                self.tick(splats, BrushFrame::default());
            }
        }
        self.studio.end_stroke();
    }

    /// 1フレームで筆から出せる量には上限があり、超えた分は薄れるので、時間を進めないフレームに分けて塗る。
    /// 穂先への補充を進んだ距離に合わせて配らないと、短いフレームや刻みの所だけ濃くなる
    fn paint_tick(&mut self, splats: Vec<Splat>, progress: f32) {
        if splats.is_empty() {
            return self.tick(splats, BrushFrame::default());
        }
        let refill_per_splat = progress / TICKS_PER_SEC / splats.len() as f32;
        let mut frames = brush_frames(splats, self.studio.params());
        for (splats, brush) in &mut frames {
            brush.dt = refill_per_splat * splats.len() as f32;
        }
        frames[0].1.dt += self.brush_clock.take();
        let (splats, brush) = frames.pop().unwrap_or_default();
        for (splats, brush) in frames {
            self.step(splats, brush, 0);
        }
        self.step_time(splats, brush);
    }

    fn line(&mut self, line: &Line) {
        let target = match line.kind() {
            LineKind::Pencil => LineLayer::Pencil,
            LineKind::Pen => LineLayer::Pen,
            LineKind::Highlight => LineLayer::Highlight,
        };
        let (stroke, eraser) = (line.stroke(), line.eraser());
        self.studio.select_layer(target.into());
        self.studio
            .edit_tools(|t| t.select_line_mode(target, eraser, false));
        *self
            .studio
            .params_mut()
            .line_radius_mut(target.line_mode(), eraser) = stroke.radius();
        let hand_smoothing = std::mem::take(&mut self.studio.params_mut().pen_smooth);
        let mut raster = LineStroke::new(target, self.studio.params());
        for (i, points) in stroke.points_per_tick().into_iter().enumerate() {
            let mut splats = Vec::new();
            for point in points {
                let (pos, pressure) = (point.pos(), point.pressure());
                if i == 0 {
                    self.studio.begin_stroke(pos, pressure);
                }
                self.studio.move_stroke(pos, pressure);
                raster.push(pos, pressure, self.studio.params(), &mut splats);
            }
            self.tick(splats, BrushFrame::default());
        }
        let mut tail = Vec::new();
        raster.finish(self.studio.params(), &mut tail);
        self.tick(tail, BrushFrame::default());
        self.studio.end_stroke();
        self.studio.params_mut().pen_smooth = hand_smoothing;
    }

    fn tick(&mut self, splats: Vec<Splat>, brush: BrushFrame) {
        self.brush_clock.tick(1);
        self.step_time(splats, brush);
    }

    fn step_time(&mut self, splats: Vec<Splat>, brush: BrushFrame) {
        self.step(splats, brush, 1);
        self.ticks += 1;
        if self.ticks.is_multiple_of(TICKS_BETWEEN_GPU_WAITS) {
            // 失敗しても、続く読み戻しが同じ理由で失敗して知らせる
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
    }

    fn show_latest(&mut self) {
        self.step(Vec::new(), BrushFrame::default(), 0);
    }

    fn step(&mut self, splats: Vec<Splat>, brush: BrushFrame, sim_steps: u32) {
        let line_target = self.studio.tools().line_target();
        let frame = Frame {
            params: *self.studio.params(),
            splats,
            sim_steps,
            line_target,
            view: ViewUniform::default(),
            brush,
        };
        self.studio.step(Some(&frame), None);
    }

    fn fail_if_refused(&mut self) -> Result<(), String> {
        let events = self.studio.take_events();
        let refused = events.iter().any(|e| matches!(e, Event::Refused(_)));
        if !refused {
            return Ok(());
        }
        let reason = events.into_iter().find_map(|e| match e {
            Event::Status(text) => Some(text),
            Event::Refused(_) | Event::Undone(_) | Event::Dried(_) => None,
        });
        Err(reason.unwrap_or_else(|| "水彩が空なので乾かせません".to_owned()))
    }
}

fn brush_frames(splats: Vec<Splat>, params: &SimParams) -> Vec<(Vec<Splat>, BrushFrame)> {
    let mut frames = vec![(Vec::new(), BrushFrame::default())];
    for mut splat in splats {
        if let Some((_, brush)) = frames.last()
            && brush.chunks == MAX_BRUSH_CHUNKS
            && brush.scale < CHUNK_MIN_SCALE
        {
            frames.push(Default::default());
        }
        if let Some((splats, brush)) = frames.last_mut() {
            brush.drag(std::slice::from_mut(&mut splat), params);
            splats.push(splat);
        }
    }
    frames
}

fn dipped_brush(dip: Dip) -> BrushLoad {
    let mut load = BrushLoad::empty();
    load.fill_water_to(dip.water);
    load.take_mix(dip.pigment, dip.pigment.iter().sum());
    load
}

#[cfg(test)]
mod tests {
    use super::*;
    use brush::load::TAKE_MIN_WATER;

    #[test]
    fn dry_brush_with_color_can_still_paint() {
        let load = |water, pigment| dipped_brush(Dip { water, pigment });
        let dry = load(0.0, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!((dry.water, dry.pigment[1]), (TAKE_MIN_WATER, 1.0));
        let half = load(0.5, [1.0, 0.5, 0.0, 0.0]);
        assert_eq!((half.water, half.pigment), (0.5, [1.0, 0.5, 0.0, 0.0]));
        assert_eq!(load(1.0, [0.0; 4]), BrushLoad::water_only());
    }

    #[test]
    fn fast_circle_stays_round() {
        let (center, radius) = (300.0, 100.0);
        let path: Vec<[f32; 2]> = (0..=32)
            .map(|i| (i as f32 * std::f32::consts::TAU / 32.0).sin_cos())
            .map(|(y, x)| [center + radius * x, center + radius * y])
            .collect();
        for speed in [600, 4000, 12000] {
            let json = format!(r#"{{"radius": 10, "speed": {speed}, "path": {path:?}}}"#);
            let stroke: Stroke = serde_json::from_str(&json).unwrap();
            let params = SimParams {
                brush_radius: 10.0,
                line_mode: LineLayer::Pen.line_mode(),
                pen_smooth: 0.0,
                ..SimParams::default()
            };
            let (mut brush, mut pen) = (Vec::new(), Vec::new());
            let mut wet = WetStroke::default();
            for point in stroke.turns_per_tick().into_iter().flatten() {
                wet.push(point.pos(), point.pressure(), &params, None, &mut brush);
            }
            let mut line = LineStroke::new(LineLayer::Pen, &params);
            for point in stroke.points_per_tick().into_iter().flatten() {
                line.push(point.pos(), point.pressure(), &params, &mut pen);
            }
            line.finish(&params, &mut pen);
            for splats in [brush, pen] {
                let off = |[x, y]: [f32; 2]| ((x - center).hypot(y - center) - radius).abs();
                let worst = splats.iter().map(|s| off(s.pos)).fold(0.0, f32::max);
                assert!(splats.len() > 30 && worst < 1.0, "速さ {speed}: {worst}");
            }
        }
    }

    #[test]
    fn fast_pen_keeps_the_corner() {
        for speed in [600, 6000, 20000] {
            let json = format!(
                r#"{{"radius": 3, "speed": {speed}, "path": [[56, 256], [256, 256], [256, 256], [256, 456]]}}"#
            );
            let stroke: Stroke = serde_json::from_str(&json).unwrap();
            let params = SimParams {
                line_mode: LineLayer::Pen.line_mode(),
                pen_smooth: 0.0,
                ..SimParams::default()
            };
            let mut pen = LineStroke::new(LineLayer::Pen, &params);
            let mut splats = Vec::new();
            for point in stroke.points_per_tick().into_iter().flatten() {
                pen.push(point.pos(), point.pressure(), &params, &mut splats);
            }
            pen.finish(&params, &mut splats);
            let from_line = |[x, y]: [f32; 2]| (x - 256.0).abs().min((y - 256.0).abs());
            let worst = splats.iter().map(|s| from_line(s.pos)).fold(0.0, f32::max);
            assert!(splats.len() > 100 && worst < 0.5, "速さ {speed}: {worst}");
        }
    }
}
