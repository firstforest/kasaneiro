use crate::headless::HeadlessCanvas;
use crate::{Frame, GpuCanvas, ViewUniform, wgpu};
use ::brush::Splat;
use ::brush::load::BrushFrame;
use journal::{Event, Events, JournalHeader, Op, read, target_from};
use lineart::LineLayer;
use params::SimParams;
use pigment::Palette;
use std::path::PathBuf;

pub struct Replay<B> {
    events: Events<B>,
    params: SimParams,
    palette: Palette,
    blobs: Vec<Vec<f32>>,
    idle: (u32, u32),
}

impl<B: AsRef<[u8]>> Replay<B> {
    /// 起点が作品の状態(`header.base`)なら、その作品ファイルのバイト列を `base` に渡す
    pub fn start(
        bytes: B,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        shader_dir: PathBuf,
        base: Option<&[u8]>,
    ) -> Result<(Self, HeadlessCanvas), String> {
        let (header, events) = read(bytes)?;
        let mut canvas =
            HeadlessCanvas::with_format(device, queue, shader_dir, header.canvas, format)?;
        if header.base {
            let base = base.ok_or("記録の起点の作品ファイルがありません")?;
            canvas.load_work(base)?;
        }
        let replay = Self::prepare(&header, events, canvas.gpu());
        replay.follow(&mut canvas);
        Ok((replay, canvas))
    }

    /// 白紙にした `canvas` の上で流し直す。起点が作品の記録は使えない
    pub fn restart_on(bytes: B, canvas: &mut GpuCanvas) -> Result<Self, String> {
        let (header, events) = read(bytes)?;
        if header.base {
            return Err(
                "作品を開いた時点からの記録は、画面のキャンバスでは流し直せません".to_owned(),
            );
        }
        if header.canvas != canvas.spec() {
            return Err("記録とキャンバスの大きさが違います".to_owned());
        }
        canvas.set_journal(None);
        canvas.clear();
        Ok(Self::prepare(&header, events, canvas))
    }

    fn prepare(header: &JournalHeader, events: Events<B>, gpu: &mut GpuCanvas) -> Self {
        gpu.set_palette(&header.palette);
        gpu.set_brush(header.brush);
        gpu.write_params(&header.params);
        Self {
            events,
            params: header.params,
            palette: header.palette.clone(),
            blobs: Vec::new(),
            idle: (0, 0),
        }
    }

    fn follow(&self, canvas: &mut HeadlessCanvas) {
        canvas.params = self.params;
        if *canvas.palette() != self.palette {
            canvas.set_palette(self.palette.clone());
        }
    }

    pub fn step(&mut self, canvas: &mut HeadlessCanvas) -> Result<Option<u32>, String> {
        let stepped = self.step_on(canvas.gpu());
        self.follow(canvas);
        stepped
    }

    pub fn step_on(&mut self, gpu: &mut GpuCanvas) -> Result<Option<u32>, String> {
        loop {
            if self.idle.1 > 0 {
                self.idle.1 -= 1;
                self.frame(gpu, Vec::new(), self.idle.0, None, BrushFrame::default());
                return Ok(Some(self.idle.0));
            }
            let Some(event) = self.events.next() else {
                return Ok(None);
            };
            match event? {
                Event::Frame {
                    params,
                    splats,
                    sim_steps,
                    line_target,
                    brush_set,
                    brush_dt,
                } => {
                    if let Some(p) = params {
                        self.params = p;
                    }
                    let brush = BrushFrame {
                        set: brush_set,
                        dt: brush_dt,
                        ..BrushFrame::default()
                    };
                    self.frame(gpu, splats, sim_steps, line_target, brush);
                    return Ok(Some(sim_steps));
                }
                Event::Idle { sim_steps, count } => self.idle = (sim_steps, count),
                Event::Op(op) => self.apply_op(gpu, &op)?,
                Event::RasterizeLine {
                    target,
                    params,
                    splats,
                    continued,
                } => {
                    if continued {
                        gpu.continue_line(target, &params, &splats)?;
                    } else {
                        gpu.rasterize_line(target, &params, &splats)?;
                    }
                }
                Event::Blob(data) => self.blobs.push(data),
                Event::WriteLine { target, blob } => {
                    let data = self
                        .blobs
                        .get(blob as usize)
                        .ok_or("制作過程の記録が、まだ出ていない線画を指しています")?;
                    gpu.write_line(target, data)?;
                }
            }
        }
    }

    pub fn run(&mut self, canvas: &mut HeadlessCanvas) -> Result<u64, String> {
        let mut steps = 0u64;
        while let Some(n) = self.step(canvas)? {
            steps += n as u64;
        }
        Ok(steps)
    }

    fn frame(
        &self,
        gpu: &mut GpuCanvas,
        splats: Vec<Splat>,
        sim_steps: u32,
        line_target: Option<LineLayer>,
        brush: BrushFrame,
    ) {
        gpu.step(&Frame {
            params: self.params,
            splats,
            sim_steps,
            line_target,
            view: ViewUniform::default(),
            brush,
        });
        gpu.poll_brush();
    }

    fn apply_op(&mut self, gpu: &mut GpuCanvas, op: &Op) -> Result<(), String> {
        match op {
            Op::Clear => gpu.clear(),
            Op::ClearWet => gpu.clear_wet(),
            Op::BackupWet => gpu.backup_wet(),
            Op::RestoreWet => gpu.restore_wet(),
            Op::ClearLine(t) => gpu.clear_line(target_from(*t)?),
            Op::SnapshotLineBase(t) => gpu.snapshot_line_base(target_from(*t)?),
            Op::RestoreLineBase(t) => gpu.restore_line_base(target_from(*t)?),
            Op::ApplyLineTransform(t, xf) => gpu.apply_line_transform(target_from(*t)?, xf)?,
            Op::TransformLine(t, xf) => gpu.transform_line(target_from(*t)?, xf)?,
            Op::SetBrush(load) => gpu.set_brush(*load),
            Op::Layers(layers) => {
                gpu.arrange_layers(layers.clone())?;
            }
            Op::MergeIntoBase(count) => gpu.merge_into_base(*count)?,
            Op::DeleteDried(index) => gpu.delete_dried_layer(*index)?,
            Op::BakeDry(palette) => gpu.bake_dry(palette)?,
            Op::FastDry => gpu.fast_dry()?,
            Op::Rewet => gpu.rewet()?,
            Op::Flood { outline, water } => gpu.flood(outline, *water)?,
            Op::SetPalette(palette) => {
                gpu.set_palette(palette);
                self.palette = palette.clone();
            }
        }
        Ok(())
    }
}
