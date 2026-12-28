use super::{GpuCanvas, ViewUniform};
use crate::readback::Readback;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug)]
pub struct WetSample {
    pub pigment: [f32; 4],
    pub water: f32,
}

impl GpuCanvas {
    /// view_buffer は表示と共有で、次フレームの encode_frame が表示用に書き直す
    pub fn snapshot(&self, view: &ViewUniform) -> Result<Vec<u8>, String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;

        self.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(view));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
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
        self.queue.submit([encoder.finish()]);
        Readback::begin(
            &self.device,
            vec![self.snapshot_buffer.clone()],
            |mut blobs| blobs.swap_remove(0),
        )
        .wait()
    }

    pub fn export_image(&self, view: &ViewUniform) -> Result<Vec<u8>, String> {
        self.begin_export_image(view)?.wait()
    }

    pub fn begin_export_image(&self, view: &ViewUniform) -> Result<Readback<Vec<u8>>, String> {
        // レンダ幅は 64 の倍数(CanvasSpec::validate)なので 256B 整列を満たす
        self.begin_display_image(view, self.render_extent())
    }

    /// 幅は 64 の倍数にする(読み戻しの行の 256B 整列)
    pub fn begin_display_image(
        &self,
        view: &ViewUniform,
        extent: wgpu::Extent3d,
    ) -> Result<Readback<Vec<u8>>, String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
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
        let bytes_per_row = extent.width * 4;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("export_readback"),
            size: u64::from(bytes_per_row) * u64::from(extent.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        self.queue
            .write_buffer(&self.view_buffer, 0, bytemuck::bytes_of(view));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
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
        self.queue.submit([encoder.finish()]);
        Ok(Readback::begin(&self.device, vec![buffer], |mut blobs| {
            blobs.swap_remove(0)
        }))
    }

    pub fn read_wet_sample(&self, x: u32, y: u32, radius: u32) -> Result<WetSample, String> {
        const TEXEL: u32 = 16; // rgba32float
        let (width, height) = (self.spec.width, self.spec.height);
        let x0 = x.min(width - 1).saturating_sub(radius);
        let y0 = y.min(height - 1).saturating_sub(radius);
        let w = (x.min(width - 1) + radius + 1).min(width) - x0;
        let h = (y.min(height - 1) + radius + 1).min(height) - y0;
        let row = (w * TEXEL).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let kind_bytes = (row * h) as u64;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("eyedropper_readback"),
            size: kind_bytes * 3,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("eyedropper_encoder"),
            });
        for (i, kind) in [0usize, 1, 2].into_iter().enumerate() {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: self.live_texture(kind),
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
        self.queue.submit([encoder.finish()]);

        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| format!("GPU の完了待ちに失敗: {e:?}"))?;
        crate::recv_mapped(&rx)?.map_err(|e| format!("スポイトの読み戻しに失敗: {e:?}"))?;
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

    pub fn render_dried_cache(&self) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("dried_cache_encoder"),
            });
        self.encode_dried_cache(&mut encoder, pipelines);
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    pub fn render_offscreen(&self) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("offscreen_encoder"),
            });
        self.encode_display_to(&mut encoder, pipelines, &self.snapshot_view);
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// フレームを挟まずに呼ばれるので、合成キャッシュが古ければ先に焼く。params_buffer は rasterize_line が別の値で
    /// 上書きしていることがあるので、dirty は下ろさず次の encode_frame に焼き直させる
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
