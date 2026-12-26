use crate::{Picture, load_palette};
use brush::load::{BrushClock, BrushFrame, BrushLoad};
use brush::{Splat, WetStroke};
use canvas::CanvasSpec;
use cue::DryAction;
use gpu::{Frame, ViewUniform, wgpu};
use lineart::{LineLayer, LineStroke};
use script::{Dip, Drying, Line, LineKind, Paint, Point, Step, Stroke, wait_ticks};
use studio::{Event, GpuHandles, Settings, Studio};
use tool::{ActiveLayer, WetTool};
use work::WorkFile;

/// 完了を待たずに積み続けると、GPU が遅い環境でメモリが膨らむ
const TICKS_BETWEEN_GPU_WAITS: u32 = 30;

/// ペンは渡された点の間を曲線でつなぐので、間が空くと台本の角が丸くふくらむ
const LINE_POINT_GAP: f32 = 1.0;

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
        for (i, point) in stroke.point_per_tick().into_iter().enumerate() {
            let (pos, pressure) = (point.pos(), point.pressure());
            if i == 0 {
                self.studio.begin_stroke(pos, pressure);
            }
            self.studio.move_stroke(pos, pressure);
            let (mut splats, mut brush) = (Vec::new(), BrushFrame::default());
            let paint_brush = (tool == WetTool::Paint).then_some(&mut brush);
            wet.push(
                pos,
                pressure,
                self.studio.params(),
                paint_brush,
                &mut splats,
            );
            self.tick(splats, brush);
        }
        self.studio.end_stroke();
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
        for (i, points) in line_points_per_tick(&stroke).into_iter().enumerate() {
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

    fn step(&mut self, splats: Vec<Splat>, mut brush: BrushFrame, sim_steps: u32) {
        let line_target = self.studio.tools().line_target();
        let paints = self.studio.tools().tool().wet() == Some(WetTool::Paint);
        if paints && !splats.is_empty() {
            brush.dt = self.brush_clock.take();
        }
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

fn dipped_brush(dip: Dip) -> BrushLoad {
    let mut load = BrushLoad::empty();
    load.fill_water_to(dip.water);
    load.take_mix(dip.pigment, dip.pigment.iter().sum());
    load
}

fn line_points_per_tick(stroke: &Stroke) -> Vec<Vec<Point>> {
    let points = stroke.point_per_tick();
    let first = points.iter().take(1).map(|&p| vec![p]);
    let rest = points
        .windows(2)
        .map(|pair| pair[0].steps_to(pair[1], LINE_POINT_GAP).collect());
    first.chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use brush::load::TAKE_MIN_WATER;
    use params::SimParams;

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
            for point in line_points_per_tick(&stroke).into_iter().flatten() {
                pen.push(point.pos(), point.pressure(), &params, &mut splats);
            }
            pen.finish(&params, &mut splats);
            let from_line = |[x, y]: [f32; 2]| (x - 256.0).abs().min((y - 256.0).abs());
            let worst = splats.iter().map(|s| from_line(s.pos)).fold(0.0, f32::max);
            assert!(splats.len() > 100 && worst < 0.5, "速さ {speed}: {worst}");
        }
    }
}
