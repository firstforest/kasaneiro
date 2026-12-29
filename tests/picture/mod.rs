use brush::Splat;
use brush::load::BrushLoad;
use canvas::CanvasSpec;
use eframe::egui::{Pos2, Rect, emath::Rot2, pos2};
use egui_kittest::Harness;
use journal::{Event, Op};
use kasaneiro::app::PaintApp;
use lineart::{LineLayer, LineTransform};
use params::SimParams;
use tool::WetTool;

#[derive(Clone)]
struct Dab {
    at: Pos2,
    radius: f32,
}

impl Dab {
    fn covers(&self, at: Pos2) -> bool {
        self.at.distance(at) <= self.radius
    }
}

#[derive(Clone)]
enum LineStep {
    Draw(Dab),
    Erase(Dab),
    Transform(LineTransform),
}

fn has_line(steps: &[LineStep], at: Pos2) -> bool {
    let Some((last, before)) = steps.split_last() else {
        return false;
    };
    match last {
        LineStep::Draw(dab) => dab.covers(at) || has_line(before, at),
        LineStep::Erase(dab) => !dab.covers(at) && has_line(before, at),
        LineStep::Transform(t) => {
            let rect = |[x0, y0, x1, y1]: [f32; 4]| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
            let (src, dst) = (rect(t.src), rect(t.dst));
            let unrotated = dst.center() + Rot2::from_angle(-t.angle) * (at - dst.center());
            let stays = !src.contains(at) && has_line(before, at);
            let brought = dst.contains(unrotated)
                && has_line(before, src.lerp_inside((unrotated - dst.min) / dst.size()));
            stays || brought
        }
    }
}

#[derive(Clone)]
struct Paint {
    dab: Dab,
    pigment: [f32; 4],
}

/// エンジンへ送った命令だけから組み立てるので、にじみ・混ざり・濃さは分からない
pub(crate) struct Picture {
    spec: CanvasSpec,
    params: SimParams,
    brush: BrushLoad,
    wet: Vec<Paint>,
    wet_backup: Vec<Paint>,
    dried: Vec<Vec<Paint>>,
    merged: Vec<Paint>,
    lines: [Vec<LineStep>; 3],
    line_base: Vec<LineStep>,
    drying_commands: usize,
    floods: Vec<(Vec<Pos2>, f32)>,
}

impl Picture {
    pub(crate) fn sent_by(harness: &Harness<'_, PaintApp>) -> Self {
        let bytes = harness.state().debug_journal().expect("記録").journal;
        let (header, events) = journal::read(&bytes).expect("記録");
        let mut picture = Self {
            spec: header.canvas,
            params: header.params,
            brush: header.brush,
            wet: Vec::new(),
            wet_backup: Vec::new(),
            dried: Vec::new(),
            merged: Vec::new(),
            lines: Default::default(),
            line_base: Vec::new(),
            drying_commands: 0,
            floods: Vec::new(),
        };
        for event in events {
            picture.apply(event.expect("記録"));
        }
        picture
    }

    /// 位置は紙の左上を (0, 0)、右下を (1, 1) とする
    pub(crate) fn has_line(&self, layer: LineLayer, at: (f32, f32)) -> bool {
        has_line(&self.lines[layer.index()], self.texel(at))
    }

    pub(crate) fn topmost_pigment(&self, at: (f32, f32)) -> Option<[f32; 4]> {
        let at = self.texel(at);
        let dried = self.dried.iter().rev().flat_map(|l| l.iter().rev());
        let mut from_top = self
            .wet
            .iter()
            .rev()
            .chain(dried)
            .chain(self.merged.iter().rev());
        from_top.find(|p| p.dab.covers(at)).map(|p| p.pigment)
    }

    pub(crate) fn pencil_look(&self) -> ([u8; 3], f32) {
        (self.params.pencil_rgb(), self.params.pencil_opacity)
    }

    pub(crate) fn paper_grain(&self) -> [f32; 3] {
        [
            self.params.paper_amp,
            self.params.paper_gran,
            self.params.paper_wet,
        ]
    }

    pub(crate) fn params(&self) -> &SimParams {
        &self.params
    }

    pub(crate) fn drying_commands(&self) -> usize {
        self.drying_commands
    }

    /// 囲んだ線(紙の左上を (0, 0)、右下を (1, 1) とする)と、張った水の量
    pub(crate) fn floods(&self) -> Vec<(Vec<(f32, f32)>, f32)> {
        let uv = |p: &Pos2| {
            (
                p.x / self.spec.width as f32,
                p.y / self.spec.height as f32,
            )
        };
        let floods = self.floods.iter();
        floods
            .map(|(outline, water)| (outline.iter().map(uv).collect(), *water))
            .collect()
    }

    fn texel(&self, (u, v): (f32, f32)) -> Pos2 {
        pos2(u * self.spec.width as f32, v * self.spec.height as f32)
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Frame {
                params,
                splats,
                line_target,
                brush_set,
                ..
            } => {
                self.params = params.unwrap_or(self.params);
                self.brush = brush_set.unwrap_or(self.brush);
                match line_target {
                    Some(layer) => self.draw_line(layer, self.params, &splats),
                    None => self.paint(&splats),
                }
            }
            Event::RasterizeLine {
                target,
                params,
                splats,
                ..
            } => self.draw_line(target, params, &splats),
            Event::WriteLine { target, .. } => self.lines[target.index()].clear(),
            Event::Op(op) => self.operate(op),
            Event::Idle { .. } | Event::Blob(_) => {}
        }
    }

    fn paint(&mut self, splats: &[Splat]) {
        if self.params.tool != WetTool::Paint.gpu_id() {
            return;
        }
        for s in splats {
            self.wet.push(Paint {
                dab: Dab {
                    at: s.pos.into(),
                    radius: self.params.radius_at(s.pressure),
                },
                pigment: self.brush.pigment,
            });
        }
    }

    fn draw_line(&mut self, layer: LineLayer, params: SimParams, splats: &[Splat]) {
        let steps = &mut self.lines[layer.index()];
        for s in splats {
            let dab = Dab {
                at: s.pos.into(),
                radius: params.radius_at_base(params.line_base_radius(), s.pressure),
            };
            steps.push(if params.line_eraser == 1 {
                LineStep::Erase(dab)
            } else {
                LineStep::Draw(dab)
            });
        }
    }

    fn operate(&mut self, op: Op) {
        match op {
            Op::Clear => {
                self.wet.clear();
                self.dried.clear();
                self.merged.clear();
                self.lines = Default::default();
            }
            Op::ClearWet => self.wet.clear(),
            Op::BackupWet => self.wet_backup.clone_from(&self.wet),
            Op::RestoreWet => self.wet.clone_from(&self.wet_backup),
            Op::BakeDry(_) => {
                self.drying_commands += 1;
                self.dried.push(std::mem::take(&mut self.wet));
            }
            Op::FastDry => self.drying_commands += 1,
            Op::DeleteDried(index) => {
                self.dried.remove(index);
            }
            Op::MergeIntoBase(count) => self.merged.extend(self.dried.drain(..count).flatten()),
            Op::ClearLine(layer) => self.lines[usize::from(layer)].clear(),
            Op::SnapshotLineBase(layer) => {
                self.line_base.clone_from(&self.lines[usize::from(layer)]);
            }
            Op::RestoreLineBase(layer) => {
                self.lines[usize::from(layer)].clone_from(&self.line_base);
            }
            Op::ApplyLineTransform(layer, transform) => {
                let steps = &mut self.lines[usize::from(layer)];
                steps.clone_from(&self.line_base);
                steps.push(LineStep::Transform(transform));
            }
            Op::TransformLine(layer, transform) => {
                self.lines[usize::from(layer)].push(LineStep::Transform(transform));
            }
            Op::Flood { outline, water } => self
                .floods
                .push((outline.into_iter().map(Pos2::from).collect(), water)),
            Op::SetBrush(load) => self.brush = load,
            Op::Layers(_) | Op::SetPalette(_) | Op::Rewet => {}
        }
    }
}
