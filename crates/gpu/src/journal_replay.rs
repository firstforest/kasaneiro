//! 制作過程の記録(`journal` crate)を headless のキャンバスへ流し直す。

use crate::headless::HeadlessCanvas;
use crate::{CanvasCallback, GpuCanvas, ViewUniform, wgpu};
use ::brush::Splat;
use ::brush::load::BrushFrame;
use journal::{Event, Events, Op, read, target_from};
use lineart::LineLayer;
use params::SimParams;

/// 記録を headless のキャンバスへ流し直す
pub struct Replay<'a> {
    events: Events<'a>,
    params: SimParams,
    blobs: Vec<Vec<f32>>,
    /// 読みかけの「入力のないフレーム」の連なり(ステップ数, 残り回数)
    idle: (u32, u32),
}

impl<'a> Replay<'a> {
    /// 記録の起点の状態のキャンバスを作る。起点が作品の状態(`header.base`)なら、その作品ファイルの
    /// バイト列を `base` に渡す。`format` は表示先フォーマット(スナップショットの見た目を決める)
    pub fn start(
        bytes: &'a [u8],
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        base: Option<&[u8]>,
    ) -> Result<(Self, HeadlessCanvas), String> {
        let (header, events) = read(bytes)?;
        let mut canvas = HeadlessCanvas::with_format(device, queue, header.canvas, format)?;
        if header.base {
            let base = base.ok_or("記録の起点の作品ファイルがありません")?;
            canvas.load_work(base)?;
        }
        canvas.set_palette(header.palette.clone());
        canvas.params = header.params;
        let (gpu, _, queue) = canvas.parts();
        gpu.set_brush(queue, header.brush);
        gpu.write_params(queue, &header.params);
        Ok((
            Self {
                events,
                params: header.params,
                blobs: Vec::new(),
                idle: (0, 0),
            },
            canvas,
        ))
    }

    /// 次の1フレームを流す(その手前の操作も流す)。進めたシミュレーションのステップ数を返す。
    /// 記録の終わりなら None
    pub fn step(&mut self, canvas: &mut HeadlessCanvas) -> Result<Option<u32>, String> {
        loop {
            if self.idle.1 > 0 {
                self.idle.1 -= 1;
                self.frame(canvas, Vec::new(), self.idle.0, None, BrushFrame::default());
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
                    self.frame(canvas, splats, sim_steps, line_target, brush);
                    return Ok(Some(sim_steps));
                }
                Event::Idle { sim_steps, count } => self.idle = (sim_steps, count),
                Event::Op(op) => apply_op(canvas, &op)?,
                Event::RasterizeLine {
                    target,
                    params,
                    splats,
                } => {
                    let (gpu, device, queue) = canvas.parts();
                    gpu.rasterize_line(device, queue, target, &params, &splats)?;
                }
                Event::Blob(data) => self.blobs.push(data),
                Event::WriteLine { target, blob } => {
                    let data = self
                        .blobs
                        .get(blob as usize)
                        .ok_or("制作過程の記録が、まだ出ていない線画を指しています")?;
                    let (gpu, _, queue) = canvas.parts();
                    gpu.write_line(queue, target, data)?;
                }
            }
        }
    }

    /// 記録を最後まで流す。進めたステップ数の合計を返す
    pub fn run(&mut self, canvas: &mut HeadlessCanvas) -> Result<u64, String> {
        let mut steps = 0u64;
        while let Some(n) = self.step(canvas)? {
            steps += n as u64;
        }
        Ok(steps)
    }

    fn frame(
        &self,
        canvas: &mut HeadlessCanvas,
        splats: Vec<Splat>,
        sim_steps: u32,
        line_target: Option<LineLayer>,
        brush: BrushFrame,
    ) {
        canvas.params = self.params;
        canvas.raw_frame(&CanvasCallback {
            params: self.params,
            splats,
            sim_steps,
            line_target,
            view: ViewUniform::default(),
            brush,
        });
    }
}

fn apply_op(canvas: &mut HeadlessCanvas, op: &Op) -> Result<(), String> {
    if let Op::SetPalette(palette) = op {
        canvas.set_palette(palette.clone());
        return Ok(());
    }
    let (gpu, device, queue): (&mut GpuCanvas, _, _) = canvas.parts();
    match op {
        Op::Clear => gpu.clear(device, queue),
        Op::ClearWet => gpu.clear_wet(device, queue),
        Op::BackupWet => gpu.backup_wet(device, queue),
        Op::RestoreWet => gpu.restore_wet(device, queue),
        Op::ClearLine(t) => gpu.clear_line(device, queue, target_from(*t)?),
        Op::SnapshotLineBase(t) => gpu.snapshot_line_base(device, queue, target_from(*t)?),
        Op::RestoreLineBase(t) => gpu.restore_line_base(device, queue, target_from(*t)?),
        Op::ApplyLineTransform(t, xf) => {
            gpu.apply_line_transform(device, queue, target_from(*t)?, xf)?
        }
        Op::TransformLine(t, xf) => gpu.transform_line(device, queue, target_from(*t)?, xf)?,
        Op::SetBrush(load) => gpu.set_brush(queue, *load),
        Op::Layers(layers) => {
            gpu.arrange_layers(queue, layers.clone())?;
        }
        Op::MergeIntoBase(count) => gpu.merge_into_base(device, queue, *count)?,
        Op::DeleteDried(index) => gpu.delete_dried_layer(device, queue, *index)?,
        Op::BakeDry(palette) => gpu.bake_dry(device, queue, palette)?,
        Op::FastDry => gpu.fast_dry(device, queue)?,
        Op::Rewet => gpu.rewet(device, queue)?,
        Op::SetPalette(_) => {}
    }
    Ok(())
}
