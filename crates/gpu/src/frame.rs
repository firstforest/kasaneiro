//! パス実行順は [`GpuCanvas::encode_frame`] が正典(アプリも headless も同じ経路を通る)

use super::{
    GpuCanvas, LINE_REDRAW_CHUNK, MAX_DIFFUSE_ITERS, MAX_RELAX_ITERS, ViewUniform, wet_writes,
};
use ::brush::Splat;
use ::brush::load::{BrushFrame, MAX_BRUSH_CHUNKS, count_chunks, merge_chunks_to_limit};
use ::tool::WetTool;
use gpu_wire::MAX_SPLATS;
use gpu_wire::SplatHeader;
use lineart::LineLayer;
use params::SimParams;
use std::sync::atomic::Ordering;

/// 動いているタイルはまとまりの頭でしか選び直さないので、まとめすぎると水がタイルの外へ出られない
const MAX_STEPS_PER_SUBMIT: u32 = 8;

#[derive(Clone)]
pub struct Frame {
    pub params: SimParams,
    pub splats: Vec<Splat>,
    pub sim_steps: u32,
    pub line_target: Option<LineLayer>,
    pub view: ViewUniform,
    pub brush: BrushFrame,
}

impl Frame {
    fn max_splats_per_submit(&self) -> usize {
        if self.line_target.is_some() {
            LINE_REDRAW_CHUNK
        } else {
            MAX_SPLATS
        }
    }

    fn paints_with_brush(&self) -> bool {
        self.line_target.is_none() && self.params.tool == WetTool::Paint.gpu_id()
    }

    fn fits_one_submit(&self) -> bool {
        self.splats.len() <= self.max_splats_per_submit()
            && self.sim_steps <= MAX_STEPS_PER_SUBMIT
            && (!self.paints_with_brush()
                || count_chunks(&self.splats) <= MAX_BRUSH_CHUNKS as usize)
    }

    fn split_to_fit_one_submit(&self) -> Vec<Frame> {
        let mut frames = self.split_splats();
        let mut steps_left = self.sim_steps;
        if let Some(last) = frames.last_mut() {
            last.sim_steps = steps_left.min(MAX_STEPS_PER_SUBMIT);
            steps_left -= last.sim_steps;
        }
        while steps_left > 0 {
            let sim_steps = steps_left.min(MAX_STEPS_PER_SUBMIT);
            steps_left -= sim_steps;
            frames.push(Frame {
                splats: Vec::new(),
                sim_steps,
                brush: BrushFrame::default(),
                ..self.clone()
            });
        }
        frames
    }

    fn split_splats(&self) -> Vec<Frame> {
        if self.splats.is_empty() {
            return vec![self.clone()];
        }
        let pieces = self.splats.chunks(self.max_splats_per_submit());
        pieces
            .enumerate()
            .map(|(i, piece)| {
                let mut splats = piece.to_vec();
                if self.paints_with_brush() {
                    merge_chunks_to_limit(&mut splats, &self.params);
                }
                Frame {
                    params: self.params,
                    splats,
                    sim_steps: 0,
                    line_target: self.line_target,
                    view: self.view,
                    brush: BrushFrame {
                        set: self.brush.set.filter(|_| i == 0),
                        dt: self.brush.dt * piece.len() as f32 / self.splats.len() as f32,
                        ..self.brush
                    },
                }
            })
            .collect()
    }
}

impl GpuCanvas {
    pub fn step(&mut self, frame: &Frame) -> bool {
        if frame.fits_one_submit() {
            return self.submit_frame(frame);
        }
        let mut brush_ran = false;
        for piece in frame.split_to_fit_one_submit() {
            brush_ran |= self.submit_frame(&piece);
        }
        brush_ran
    }

    fn submit_frame(&mut self, frame: &Frame) -> bool {
        // 前のフレームの読み戻しのコピーは submit 済み
        self.poll_brush();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let brush_ran = self.encode_frame(&mut encoder, frame);
        self.queue.submit([encoder.finish()]);
        brush_ran
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(pipelines) = &self.pipelines else {
            return;
        };
        pass.set_pipeline(&pipelines.display);
        pass.set_bind_group(0, &self.display_bind_groups[self.current], &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
    }

    #[expect(clippy::too_many_lines)]
    fn encode_frame(&mut self, encoder: &mut wgpu::CommandEncoder, frame: &Frame) -> bool {
        let canvas = self;
        canvas.rec(|j| {
            j.frame(
                &frame.params,
                &frame.splats,
                frame.sim_steps,
                frame.line_target,
                &frame.brush,
            );
        });
        canvas.write_params(&frame.params);
        canvas
            .queue
            .write_buffer(&canvas.view_buffer, 0, bytemuck::bytes_of(&frame.view));
        // 筆の中身の置き換えはこのフレームの splat より前に効く
        if let Some(load) = frame.brush.set {
            canvas.brush.set(&canvas.queue, load);
        }

        let splats = &frame.splats;
        let splat_count = splats.len();
        let line_range = frame
            .line_target
            .filter(|_| splat_count > 0)
            .and_then(|_| canvas.line_dispatch(&frame.params, splats));
        // tilescan が前フレームの fluid_count・位置でタイルを立て続けないよう、splat 0 個のフレームでも毎回書く
        let header = SplatHeader {
            count: splat_count as u32,
            fluid_count: if frame.line_target.is_none() {
                splat_count as u32
            } else {
                0
            },
            brush_dt: frame.brush.dt,
            line_origin: line_range.map_or(0, |r| r.packed_origin()),
        };
        let mut bytes = Vec::with_capacity(
            std::mem::size_of::<SplatHeader>() + splat_count * std::mem::size_of::<Splat>(),
        );
        bytes.extend_from_slice(bytemuck::bytes_of(&header));
        bytes.extend_from_slice(bytemuck::cast_slice(splats));
        canvas.queue.write_buffer(&canvas.splat_buffer, 0, &bytes);
        let run_splat = splat_count > 0 && frame.line_target.is_none();
        let paint = frame.params.tool == WetTool::Paint.gpu_id();
        // 塊が2つ以上なら、塊ごとに splat_buffer の先頭へコピーして splat → brush パスを回す。補充の時間は塊に等分する
        let chunk_copies = if run_splat && paint {
            canvas.write_brush_chunks(splats, frame.brush.dt)
        } else {
            Vec::new()
        };

        let cache_key = (
            frame.params.pigment_density.to_bits(),
            frame.params.compose_mode,
            frame.params.edge_aa.to_bits(),
        );
        if let Some(pipelines) = &canvas.pipelines
            && (canvas.dried_cache_dirty.load(Ordering::Relaxed)
                || canvas.dried_cache_key != Some(cache_key))
        {
            canvas.encode_dried_cache(encoder, pipelines);
            canvas.dried_cache_dirty.store(false, Ordering::Relaxed);
            canvas.dried_cache_key = Some(cache_key);
        }

        let mut current = canvas.current;
        let mut brush_ran = false;
        if let Some(pipelines) = &canvas.pipelines {
            let [wx, wy] = canvas.sim_workgroups();

            // 流体パスが清書ペンの線を sampled で読むので、同一 compute パスに混ぜると read_write と使用範囲が衝突する
            if let Some(target) = frame.line_target
                && let Some(range) = line_range
            {
                let mut line_pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("line_pass"),
                    timestamp_writes: None,
                });
                line_pass.set_pipeline(pipelines.compute("linesplat.wgsl"));
                line_pass.set_bind_group(0, canvas.raster_bind_group(target), &[]);
                line_pass.dispatch_workgroups(range.groups[0], range.groups[1], 1);
            }

            let bind_groups = &canvas.compute_bind_groups;
            // tiledilate の dirty 更新は、このフレームに湿レイヤーを3枚とも書くパス(splat か transfer)が進むことを前提にしている
            if !run_splat && frame.sim_steps == 0 {
                canvas.brush.encode_readback(encoder);
                return false;
            }
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("sim_pass"),
                timestamp_writes: None,
            });

            // 同一パス内の storage RAW ハザードは wgpu が自動バリアで解決する
            let [tx, ty] = canvas.tiles.map(|n| n.div_ceil(8));
            pass.set_pipeline(pipelines.compute("tilescan.wgsl"));
            pass.set_bind_group(0, &canvas.tilescan_bind_groups[current], &[]);
            pass.dispatch_workgroups(tx, ty, 1);
            pass.set_pipeline(pipelines.compute("tiledilate.wgsl"));
            pass.set_bind_group(0, &canvas.tiledilate_bind_group, &[]);
            pass.dispatch_workgroups(tx, ty, 1);

            let mut run = |pass: &mut wgpu::ComputePass, shader: &str| {
                pass.set_pipeline(pipelines.compute(shader));
                pass.set_bind_group(0, &bind_groups[current], &[]);
                pass.dispatch_workgroups(wx, wy, 1);
                current ^= wet_writes(shader);
            };

            if run_splat {
                let rounds = chunk_copies.len().max(1);
                for i in 0..rounds {
                    // パスの中ではコピーできないので、パスの外で積む
                    if let Some(&(offset, size)) = chunk_copies.get(i) {
                        drop(pass);
                        encoder.copy_buffer_to_buffer(
                            &canvas.splat_chunks,
                            offset,
                            &canvas.splat_buffer,
                            0,
                            size,
                        );
                        pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("sim_pass"),
                            timestamp_writes: None,
                        });
                    }
                    run(&mut pass, "splat.wgsl");
                    // テクスチャは読み書きしないので、筆のバッファが同じならどの bind group でもよい
                    if paint {
                        pass.set_pipeline(pipelines.compute("brush.wgsl"));
                        pass.set_bind_group(0, &bind_groups[0], &[]);
                        pass.dispatch_workgroups(1, 1, 1);
                        brush_ran = true;
                    }
                }
            }
            let relax_iters = frame.params.relax_iters.clamp(1, MAX_RELAX_ITERS);
            let diffuse_iters = frame.params.diffuse_iters.min(MAX_DIFFUSE_ITERS);
            for _ in 0..frame.sim_steps {
                run(&mut pass, "velocity.wgsl");
                for _ in 0..relax_iters {
                    run(&mut pass, "relax.wgsl");
                }
                if frame.params.edge_eta > 0.0 {
                    run(&mut pass, "flowout.wgsl");
                }
                run(&mut pass, "advect.wgsl");
                for _ in 0..diffuse_iters {
                    run(&mut pass, "diffuse.wgsl");
                }
                run(&mut pass, "transfer.wgsl");
            }
        }
        canvas.current = current;
        if brush_ran {
            canvas.brush.touched();
        }
        canvas.brush.encode_readback(encoder);
        brush_ran
    }
}

impl GpuCanvas {
    /// 塊が1つなら何も書かず空を返す(フレーム全体のヘッダのまま1回で置く)。
    fn write_brush_chunks(&self, splats: &[Splat], brush_dt: f32) -> Vec<(u64, u64)> {
        let starts: Vec<usize> = std::iter::once(0)
            .chain((1..splats.len()).filter(|&i| splats[i].starts_chunk()))
            .collect();
        if starts.len() < 2 {
            return Vec::new();
        }
        let dt = brush_dt / starts.len() as f32;
        let mut bytes = Vec::with_capacity(
            starts.len() * std::mem::size_of::<SplatHeader>() + std::mem::size_of_val(splats),
        );
        let mut copies = Vec::with_capacity(starts.len());
        for (k, &start) in starts.iter().enumerate() {
            let end = starts.get(k + 1).copied().unwrap_or(splats.len());
            let chunk = &splats[start..end];
            let header = SplatHeader {
                count: chunk.len() as u32,
                fluid_count: chunk.len() as u32,
                brush_dt: dt,
                line_origin: 0,
            };
            let offset = bytes.len() as u64;
            bytes.extend_from_slice(bytemuck::bytes_of(&header));
            bytes.extend_from_slice(bytemuck::cast_slice(chunk));
            copies.push((offset, bytes.len() as u64 - offset));
        }
        self.queue.write_buffer(&self.splat_chunks, 0, &bytes);
        copies
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::brush::load::BrushLoad;

    fn frame_with(splat_count: usize, line_target: Option<LineLayer>) -> Frame {
        Frame {
            params: SimParams::default(),
            splats: (0..splat_count)
                .map(|i| Splat::new([i as f32, 0.0], [1.0, 0.0], 1.0))
                .collect(),
            sim_steps: 3,
            line_target,
            view: ViewUniform::default(),
            brush: BrushFrame {
                set: Some(BrushLoad::standard(0)),
                dt: 0.5,
                ..BrushFrame::default()
            },
        }
    }

    #[test]
    fn split_frame_keeps_every_splat_and_the_elapsed_time() {
        for line_target in [None, Some(LineLayer::Pen)] {
            let frame = frame_with(MAX_SPLATS * 2 + 5, line_target);
            let pieces = frame.split_to_fit_one_submit();
            assert!(pieces.iter().all(|p| p.splats.len() <= MAX_SPLATS));
            let positions = |splats: &[Splat]| splats.iter().map(|s| s.pos).collect::<Vec<_>>();
            let joined: Vec<_> = pieces.iter().flat_map(|p| positions(&p.splats)).collect();
            assert_eq!(joined, positions(&frame.splats));

            let (last, before) = pieces.split_last().unwrap();
            assert_eq!(last.sim_steps, 3);
            assert!(before.iter().all(|p| p.sim_steps == 0));
            assert!(pieces[0].brush.set.is_some());
            assert!(pieces[1..].iter().all(|p| p.brush.set.is_none()));
            let dt: f32 = pieces.iter().map(|p| p.brush.dt).sum();
            assert!((dt - 0.5).abs() < 1e-4, "{dt}");
        }
    }

    #[test]
    fn long_wait_is_split_without_painting_again() {
        for splat_count in [0, 5] {
            let frame = Frame {
                sim_steps: 50,
                ..frame_with(splat_count, None)
            };
            let pieces = frame.split_to_fit_one_submit();
            assert!(pieces.iter().all(Frame::fits_one_submit));
            assert_eq!(pieces.iter().map(|p| p.sim_steps).sum::<u32>(), 50);
            assert_eq!(pieces[0].splats.len(), splat_count);
            assert!(pieces[0].brush.set.is_some());
            for later in &pieces[1..] {
                assert!(later.splats.is_empty());
                assert_eq!(later.brush, BrushFrame::default());
            }
        }
    }
}
