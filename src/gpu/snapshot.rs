//! 見た目の読み戻し: 書き出し(レンダ格子)とスナップショット(シミュ格子)。
//!
//! どちらも display と同じシェーダー(fs_main)をスナップショット用フォーマットでオフスクリーンに焼き、
//! テクスチャ → バッファ → map で RGBA8 の Vec に読み戻す。PNG 書き出しはレンダ格子の
//! [`GpuCanvas::export_image`]、動画・スポイト・検査はシミュ格子の [`GpuCanvas::snapshot`] を使う。
//! スポイト用に湿レイヤーの顔料と水を小さな窓だけ読み戻す [`GpuCanvas::read_wet_sample`] もここに置く。
//! 作品保存の読み戻しは persist.rs に別にある。

use super::{GpuCanvas, ViewUniform};
use eframe::egui_wgpu::wgpu;
use std::sync::atomic::Ordering;

/// スポイトが窓の平均で読む湿レイヤーの中身
#[derive(Clone, Copy, Debug)]
pub struct WetSample {
    /// 浮遊 + 沈着顔料(4スロット)の1テクセルあたり平均
    pub pigment: [f32; 4],
    /// 水位の1テクセルあたり平均
    pub water: f32,
}

impl GpuCanvas {
    /// 現在のキャンバス表示を RGBA8(行連続、シミュ格子の幅×高さ)で読み戻す。
    /// display と同じシェーダー・同じ表示モードで、ビュー変換 `view` を当てて焼く
    /// (動画・検査は `ViewUniform::default()` = 全体・無回転、スポイトは画面と同じビュー)。
    /// view_buffer は表示と共有で、次フレームの encode_frame が表示用に書き直す。
    /// GPU 完了を同期で待つ(手動操作なので 1 フレームの停止は許容)。
    pub fn snapshot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &ViewUniform,
    ) -> Result<Vec<u8>, String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;

        queue.write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(view));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("snapshot_encoder"),
        });
        self.encode_display_to(&mut encoder, pipelines, &self.snapshot_view);
        encoder.copy_texture_to_buffer(
            self.snapshot_texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.snapshot_buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    // シミュ幅は 64 の倍数(CanvasSpec::validate)なので 256B 整列を満たす
                    bytes_per_row: Some(self.spec.width * 4),
                    rows_per_image: None,
                },
            },
            self.extent(),
        );
        queue.submit([encoder.finish()]);
        read_mapped(device, &self.snapshot_buffer)
    }

    /// 書き出し画像を RGBA8(行連続、レンダ格子の幅×高さ)で読み戻す。
    /// fs_main をレンダ格子の大きさのターゲットへビュー全体に描く(`view` が全体・無回転なら
    /// レンダ格子の画素と 1:1)。ターゲットと読み戻しバッファは呼ぶたびに作って捨てる。
    /// view_buffer の扱いと同期待ちは [`Self::snapshot`] と同じ
    pub fn export_image(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &ViewUniform,
    ) -> Result<Vec<u8>, String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let extent = self.render_extent();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("export_target"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.snapshot_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target = texture.create_view(&wgpu::TextureViewDescriptor::default());
        // レンダ幅は 64 の倍数(CanvasSpec::validate)なので 1 行 = 幅×4 バイトが 256B 整列を満たす
        let bytes_per_row = self.spec.render_width * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("export_readback"),
            size: u64::from(bytes_per_row) * u64::from(self.spec.render_height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        queue.write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(view));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("export_encoder"),
        });
        self.encode_display_to(&mut encoder, pipelines, &target);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        read_mapped(device, &buffer)
    }

    /// スポイト: キャンバステクセル (x, y) を中心とする (2·radius+1)² の窓で、湿レイヤーの
    /// 浮遊 + 沈着顔料(4スロット)と水位の1テクセルあたり平均を読み戻す。窓はキャンバス内に切り詰める。
    /// GPU 完了を同期で待つ(クリック1回の操作なので 1 フレームの停止は許容)
    pub fn read_wet_sample(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        x: u32,
        y: u32,
        radius: u32,
    ) -> Result<WetSample, String> {
        const TEXEL: u32 = 16; // rgba32float
        let (width, height) = (self.spec.width, self.spec.height);
        let x0 = x.min(width - 1).saturating_sub(radius);
        let y0 = y.min(height - 1).saturating_sub(radius);
        let w = (x.min(width - 1) + radius + 1).min(width) - x0;
        let h = (y.min(height - 1) + radius + 1).min(height) - y0;
        let row = (w * TEXEL).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let kind_bytes = (row * h) as u64;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("eyedropper_readback"),
            size: kind_bytes * 3,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("eyedropper_encoder"),
        });
        // [水(r = 水位), 浮遊, 沈着] の3種類
        for (i, kind) in [0usize, 1, 2].into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.textures[kind][self.current],
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: kind_bytes * i as u64,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        queue.submit([encoder.finish()]);

        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| format!("GPU の完了待ちに失敗: {e:?}"))?;
        rx.recv()
            .map_err(|e| format!("map コールバックが届きません: {e}"))?
            .map_err(|e| format!("スポイトの読み戻しに失敗: {e:?}"))?;
        let data = slice.get_mapped_range();
        let floats: &[f32] = bytemuck::cast_slice(&data);
        let mut sum = [0.0f32; 4];
        let mut water = 0.0f32;
        let row_floats = (row / 4) as usize;
        for k in 0..3 {
            let base = (kind_bytes / 4) as usize * k;
            for yy in 0..h as usize {
                for xx in 0..w as usize {
                    let at = base + yy * row_floats + xx * 4;
                    if k == 0 {
                        water += floats[at];
                    } else {
                        for (c, s) in sum.iter_mut().enumerate() {
                            *s += floats[at + c];
                        }
                    }
                }
            }
        }
        drop(data);
        buffer.unmap();
        let n = (w * h) as f32;
        Ok(WetSample {
            pigment: sum.map(|s| s / n),
            water: water / n,
        })
    }

    /// 乾燥レイヤーの合成キャッシュを1回焼く(display.wgsl の dried_cache_main)。
    /// 焼き直しコストの計測(tests/perf_bench.rs)用で、完了は待たない
    pub fn render_dried_cache(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("dried_cache_encoder"),
        });
        self.encode_dried_cache(&mut encoder, pipelines);
        queue.submit([encoder.finish()]);
        Ok(())
    }

    /// display と同じシェーダーでオフスクリーン(snapshot_texture、シミュ格子)に1回描く。読み戻しはしない。
    /// 表示コストの計測(tests/perf_bench.rs)用で、完了は待たない
    pub fn render_offscreen(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("offscreen_encoder"),
        });
        self.encode_display_to(&mut encoder, pipelines, &self.snapshot_view);
        queue.submit([encoder.finish()]);
        Ok(())
    }

    /// display と同じシェーダーで `target`(スナップショット用フォーマット)へ描く描画を積む。
    /// フレームを挟まずに呼ばれる(乾かした直後のスナップショットなど)ので、
    /// 合成キャッシュが古ければ先に焼く。dirty は下ろさず、次の encode_frame がそのフレームの
    /// SimParams で焼き直す(params_buffer は rasterize_line が別の値で上書きしていることがある)
    fn encode_display_to(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &super::Pipelines,
        target: &wgpu::TextureView,
    ) {
        if self.dried_cache_dirty.load(Ordering::Relaxed) {
            self.encode_dried_cache(encoder, pipelines);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("snapshot_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipelines.snapshot);
        pass.set_bind_group(0, &self.display_bind_groups[self.current], &[]);
        pass.draw(0..3, 0..1);
    }
}

/// submit 済みのコピー先 `buffer` を map し、GPU 完了を同期待ちしてからバイト列へ読み出して unmap する
fn read_mapped(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .map_err(|e| format!("GPU の完了待ちに失敗: {e:?}"))?;
    rx.recv()
        .map_err(|e| format!("map コールバックが届きません: {e}"))?
        .map_err(|e| format!("読み戻しバッファの map に失敗: {e:?}"))?;
    let data = slice.get_mapped_range().to_vec();
    buffer.unmap();
    Ok(data)
}
