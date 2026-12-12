//! フレーム描画コールバック(egui-wgpu)。
//!
//! `CanvasCallback` は src/app/ui/canvas.rs で組み立てて egui の PaintCallback として渡され、
//! prepare で compute パス(splat → シミュレーション本体)を積み、paint で表示する。
//! compute を積む本体は [`GpuCanvas::encode_frame`] で、headless 駆動(e2e)も同じ経路を通る。
//! パス実行順(encode_frame 内)はシミュレーションの心臓部で、ここがその正典。

use super::{
    GpuCanvas, LineTarget, MAX_DIFFUSE_ITERS, MAX_RELAX_ITERS, MixCanvas, ViewUniform, wet_writes,
};
use eframe::egui_wgpu::{self, wgpu};
use paint_core::load::{BrushFrame, MAX_BRUSH_CHUNKS};
use paint_core::sim::{MAX_SPLATS, SimParams, Splat, SplatHeader};
use paint_core::tool::WetTool;
use std::sync::atomic::Ordering;

/// 1フレーム分の描画データ。src/app/ui/canvas.rs で組み立てて PaintCallback として渡す。
pub struct CanvasCallback {
    pub params: SimParams,
    pub splats: Vec<Splat>,
    /// このフレームで進めるシミュレーションステップ数(H6: 0=一時停止中)
    pub sim_steps: u32,
    /// ラスタ線画ツール(M4.5a)選択中の描画先。Some のときは splat を流体でなく
    /// 対応する線画テクスチャへ linesplat.wgsl で直描きする(水は注入しない)
    pub line_target: Option<LineTarget>,
    /// パン/ズーム(M6): display の画面 uv → キャンバス uv 変換。毎フレーム反映する
    pub view: ViewUniform,
    /// 塗る筆の中身への指示(置き換え・穂先の残りの予測・補充の時間)
    pub brush: BrushFrame,
}

impl egui_wgpu::CallbackTrait for CanvasCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(canvas) = callback_resources.get_mut::<GpuCanvas>() {
            // 前のフレームの筆の中身の読み戻し(そのコピーは submit 済み)
            canvas.poll_brush(device);
            canvas.encode_frame(queue, egui_encoder, self);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: eframe::egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(canvas) = callback_resources.get::<GpuCanvas>() else {
            return;
        };
        let Some(pipelines) = &canvas.pipelines else {
            return;
        };
        // egui-wgpu がビューポートをコールバック矩形に設定済みなので、
        // フルスクリーン三角形がそのままキャンバス領域に収まる
        render_pass.set_pipeline(&pipelines.display);
        render_pass.set_bind_group(0, &canvas.display_bind_groups[canvas.current], &[]);
        render_pass.draw(0..3, 0..1);
    }
}

impl GpuCanvas {
    /// 1フレーム分(splat 注入 → シミュレーション `frame.sim_steps` ステップ)の compute パスを
    /// `encoder` に積む。egui の prepare と headless 駆動([`crate::headless`])の共通経路で、
    /// submit は呼び出し側が行う。筆の中身を書き換えうるパス(brush.wgsl)を積んだら true
    pub fn encode_frame(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &CanvasCallback,
    ) -> bool {
        let canvas = self;
        canvas.rec(|j| {
            let splats = &frame.splats[..frame.splats.len().min(MAX_SPLATS)];
            j.frame(
                &frame.params,
                splats,
                frame.sim_steps,
                frame.line_target,
                &frame.brush,
            );
        });
        canvas.write_params(queue, &frame.params);
        // M6: パン/ズームの変換を display 用 uniform へ(compute には影響しない)
        queue.write_buffer(&canvas.view_buffer, 0, bytemuck::bytes_of(&frame.view));
        // 筆の中身の置き換えはこのフレームの splat より前に効く
        if let Some(load) = frame.brush.set {
            canvas.brush.set(queue, load);
        }

        if frame.splats.len() > MAX_SPLATS {
            log::warn!(
                "1フレームの splat が上限を超えたため {} 個を切り捨てます({} > {MAX_SPLATS})",
                frame.splats.len() - MAX_SPLATS,
                frame.splats.len()
            );
        }
        let splat_count = frame.splats.len().min(MAX_SPLATS);
        let splats = &frame.splats[..splat_count];
        // 線画ツールのフレームは splat の足跡を覆うレンダ格子の範囲だけ回す
        let line_range = frame
            .line_target
            .filter(|_| splat_count > 0)
            .and_then(|_| canvas.line_dispatch(&frame.params, splats));
        // ヘッダは splat 0 個のフレームでも毎回書く(tilescan が前フレームの count・位置で
        // タイルを立て続けないように)。線画ツールのフレームは流体側に splat を見せない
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
        queue.write_buffer(&canvas.splat_buffer, 0, &bytes);
        let run_splat = splat_count > 0 && frame.line_target.is_none();
        let paint = frame.params.tool == WetTool::Paint.gpu_id();
        // 塗る筆の受け渡しの塊(splat の chunk 印で切る)。2つ以上なら、塊ごとのヘッダ + splat 列を
        // splat_chunks に並べ、塊ごとに splat_buffer の先頭へコピーして splat → brush パスを回す。
        // 補充の時間は塊に等分する。tilescan は上で書いたフレーム全体のヘッダを読む
        let chunk_copies = if run_splat && paint {
            canvas.write_brush_chunks(queue, splats, frame.brush.dt)
        } else {
            Vec::new()
        };

        // 乾燥レイヤーの合成キャッシュ: レイヤー側が変わったか、キャッシュに効く SimParams が
        // 変わったフレームだけ焼き直す(display はこのフレームの paint でキャッシュを読む)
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

            // ラスタ線画(M4.5a/c): 対象の線画テクスチャ(read_write、レンダ格子)へ、splat の足跡を
            // 覆う範囲だけ直描きする。
            // 流体パスが清書ペンの線を sampled で読む(M4.5b の透水率)ため、同一 compute パスに
            // 混ぜると同じテクスチャが read_write と sampled を兼ねて使用範囲が衝突する。別パスに分ける。
            // ブラシ入力は一時停止中でも反映する(湿レイヤーを書かないので current は反転しない)。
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
            // ping-pong するパスが1つもないフレーム(一時停止中で筆も流体へ流さない)は
            // タイル判定ごと積まない。tiledilate の dirty 更新は「このフレームに湿レイヤーを3枚とも書く
            // パス(splat か transfer)が進む」ことを前提にしているため(tiledilate.wgsl)。
            // active は前フレームの値が残る
            if !run_splat && frame.sim_steps == 0 {
                canvas.brush.encode_readback(encoder);
                return false;
            }
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("sim_pass"),
                timestamp_writes: None,
            });

            // アクティブタイル(M6): シミュ本体より前にタイルの状態を作る。
            // tilescan(濡れ+ブラシ→raw_active)→ tiledilate(1タイル膨張+dirty→active)。
            // 以降の splat / sim 各パスは active を読み、ACTIVE だけ計算・COPY はコピー・COLD は何もしない。
            // active_tiles=0 のときは tilescan が全タイルを有効化するので全面計算に戻る。
            // 同一パス内の storage RAW ハザードは wgpu が自動バリアで解決する(テクスチャ ping-pong と同様)
            let [tx, ty] = canvas.tiles.map(|n| n.div_ceil(8));
            pass.set_pipeline(pipelines.compute("tilescan.wgsl"));
            pass.set_bind_group(0, &canvas.tilescan_bind_groups[current], &[]);
            pass.dispatch_workgroups(tx, ty, 1);
            pass.set_pipeline(pipelines.compute("tiledilate.wgsl"));
            pass.set_bind_group(0, &canvas.tiledilate_bind_group, &[]);
            pass.dispatch_workgroups(tx, ty, 1);

            // 1 dispatch = 3枚の最新の面を読み、そのパスが書くテクスチャだけもう片方の面へ書いて
            // 反転する(ping-pong はテクスチャごと)
            let mut run = |pass: &mut wgpu::ComputePass, shader: &str| {
                pass.set_pipeline(pipelines.compute(shader));
                pass.set_bind_group(0, &bind_groups[current], &[]);
                pass.dispatch_workgroups(wx, wy, 1);
                current ^= wet_writes(shader);
            };

            // 流体ツールのときだけ splat を流す(ラスタツールは上の line_pass で処理済み)
            if run_splat {
                let rounds = chunk_copies.len().max(1);
                for i in 0..rounds {
                    // 塊ごとの splat 列は splat_buffer の先頭へコピーしてから置く(コピーはパスの外で積む)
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
                    // 塗る筆: 受け渡しの集計を穂先へ反映し、腹から補充する。テクスチャは読み書き
                    // しない(ping-pong しない)ので、筆のバッファが同じならどの bind group でもよい
                    if paint {
                        pass.set_pipeline(pipelines.compute("brush.wgsl"));
                        pass.set_bind_group(0, &bind_groups[0], &[]);
                        pass.dispatch_workgroups(1, 1, 1);
                        brush_ran = true;
                    }
                }
            }
            // 1 ステップ = 速度更新 → 発散緩和 × N → FlowOutward → 移流
            //   → 顔料拡散 × N → 吸着/脱着+蒸発(パス実行順はここがハードコードの正典)
            let relax_iters = frame.params.relax_iters.clamp(1, MAX_RELAX_ITERS);
            let diffuse_iters = frame.params.diffuse_iters.min(MAX_DIFFUSE_ITERS);
            for _ in 0..frame.sim_steps {
                run(&mut pass, "velocity.wgsl");
                for _ in 0..relax_iters {
                    run(&mut pass, "relax.wgsl");
                }
                // エッジダークニング(M1d)。η=0 ならぼかしの読み出しごと省略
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
    /// 塗る筆の splat 列を受け渡しの塊(先頭と `Splat::chunk` = 1 の splat から始まる区間)に切り、
    /// 塊ごとの「ヘッダ + splat 列」を splat_chunks に書く。返すのは塊ごとの (オフセット, バイト数)。
    /// 塊が1つなら何も書かず空を返す(フレーム全体のヘッダのまま1回で置く)。塊の数は
    /// MAX_BRUSH_CHUNKS までで、それを超える印は前の塊に含める
    fn write_brush_chunks(
        &self,
        queue: &wgpu::Queue,
        splats: &[Splat],
        brush_dt: f32,
    ) -> Vec<(u64, u64)> {
        let mut starts: Vec<usize> = std::iter::once(0)
            .chain((1..splats.len()).filter(|&i| splats[i].chunk > 0.5))
            .collect();
        starts.truncate(MAX_BRUSH_CHUNKS as usize);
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
        queue.write_buffer(&self.splat_chunks, 0, &bytes);
        copies
    }
}

/// 混色皿([`MixCanvas`])の1フレーム分。中身は本体と同じ [`CanvasCallback`] で、
/// src/app/ui/mixpad.rs で組み立てる。`brush.set` は使わない(筆の置き換えは本体のキャンバスが受け持つ)
pub struct MixCallback(pub CanvasCallback);

impl egui_wgpu::CallbackTrait for MixCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let brush_ran = callback_resources
            .get_mut::<MixCanvas>()
            .is_some_and(|mix| mix.0.encode_frame(queue, egui_encoder, &self.0));
        // 筆のバッファは本体と共有しているので、読み戻しは本体の側で積む(本体のコールバックは
        // 右パネルの皿より後に積まれるので、同じフレームの本体の encode_frame が読み戻す)
        if brush_ran && let Some(canvas) = callback_resources.get_mut::<GpuCanvas>() {
            canvas.brush_touched_elsewhere();
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: eframe::egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(MixCanvas(canvas)) = callback_resources.get::<MixCanvas>() else {
            return;
        };
        let Some(pipelines) = &canvas.pipelines else {
            return;
        };
        render_pass.set_pipeline(&pipelines.display);
        render_pass.set_bind_group(0, &canvas.display_bind_groups[canvas.current], &[]);
        render_pass.draw(0..3, 0..1);
    }
}
