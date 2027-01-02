//! ping-pong の parity は保存しない。復元時は常に parity 0 側へ書き込み `current = 0` に正規化する

use super::{BASE_SLICES, GpuCanvas, TEX_KINDS};
use crate::readback::Readback;
use layers::LayerStack;
use work::WorkTextures;

const RGBA32: u32 = 16;
const R32: u32 = 4;
const RGBA16: u32 = 8;

impl GpuCanvas {
    pub fn export_state(&self) -> Result<WorkTextures, String> {
        self.begin_export_state().wait()
    }

    /// 作品ファイルのブロブと同じ順に並ぶ。全テクスチャが同じ時点の中身になるよう、全コピーを1回の submit にまとめる
    pub fn copy_state(&self) -> Vec<wgpu::Buffer> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("work_readback_encoder"),
            });
        let wet: Vec<wgpu::Buffer> = (0..TEX_KINDS)
            .map(|kind| self.copy_texture(&mut encoder, self.live_texture(kind), 0, RGBA32))
            .collect();
        // 統合・削除で空いたスロットは LayerStack::compact が詰めるので、使用スロットは常に連続 0..len
        let dried: Vec<wgpu::Buffer> = (0..self.layers.len() as u32)
            .map(|slot| self.copy_texture(&mut encoder, &self.dried_texture, slot, RGBA32))
            .collect();
        let lines: Vec<wgpu::Buffer> = self
            .line_textures
            .iter()
            .map(|t| self.copy_texture(&mut encoder, t, 0, R32))
            .collect();
        let base: Vec<wgpu::Buffer> = if self.layers.has_base() {
            (0..BASE_SLICES as u32)
                .map(|slice| self.copy_texture(&mut encoder, &self.base_texture, slice, RGBA16))
                .collect()
        } else {
            Vec::new()
        };
        self.queue.submit([encoder.finish()]);
        [wet, dried, lines, base].concat()
    }

    pub fn begin_export_state(&self) -> Readback<WorkTextures> {
        let dried_count = self.layers.len();
        let has_base = self.layers.has_base();
        Readback::begin(&self.device, self.copy_state(), move |blobs| {
            // 数百 MB になるので、f32 に直した分の元のバイト列は1つずつ手放す
            let mut blobs = blobs.into_iter();
            let mut f32s = |n: usize| -> Vec<Vec<f32>> {
                blobs
                    .by_ref()
                    .take(n)
                    .map(|v| bytemuck::pod_collect_to_vec(&v))
                    .collect()
            };
            WorkTextures {
                wet: f32s(TEX_KINDS).try_into().expect("湿レイヤー3枚"),
                dried: f32s(dried_count),
                lines: f32s(3).try_into().expect("線画3枚"),
                base: has_base.then(|| {
                    blobs
                        .flat_map(|v| bytemuck::pod_collect_to_vec::<u8, u16>(&v))
                        .collect()
                }),
            }
        })
    }

    pub fn read_line(&self, target: lineart::LineLayer) -> Result<Vec<f32>, String> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("line_readback_encoder"),
            });
        let staging = self.copy_texture(&mut encoder, &self.line_textures[target.index()], 0, R32);
        self.queue.submit([encoder.finish()]);
        Readback::begin(&self.device, vec![staging], |blobs| {
            bytemuck::pod_collect_to_vec(&blobs[0])
        })
        .wait()
    }

    /// アクティブタイルが書き込みを省くタイルでは2枚が一致している前提なので、全部乾いた状態では 0 になるはず
    pub fn pingpong_mismatch(&self) -> Result<[usize; TEX_KINDS], String> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pingpong_readback_encoder"),
            });
        let stagings: Vec<wgpu::Buffer> = (0..TEX_KINDS)
            .flat_map(|kind| [0, 1].map(|parity| (kind, parity)))
            .map(|(kind, parity)| {
                self.copy_texture(&mut encoder, &self.textures[kind][parity], 0, RGBA32)
            })
            .collect();
        self.queue.submit([encoder.finish()]);
        let blobs = Readback::begin(&self.device, stagings, |blobs| blobs).wait()?;
        Ok(std::array::from_fn(|kind| {
            blobs[kind * 2]
                .chunks(RGBA32 as usize)
                .zip(blobs[kind * 2 + 1].chunks(RGBA32 as usize))
                .filter(|(a, b)| a != b)
                .count()
        }))
    }

    pub fn export_wet(&self) -> Result<[Vec<f32>; TEX_KINDS], String> {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wet_readback_encoder"),
            });
        let buffers: Vec<wgpu::Buffer> = (0..TEX_KINDS)
            .map(|kind| self.copy_texture(&mut encoder, self.live_texture(kind), 0, RGBA32))
            .collect();
        self.queue.submit([encoder.finish()]);
        Readback::begin(&self.device, buffers, |blobs| {
            let wet: Vec<Vec<f32>> = blobs
                .into_iter()
                .map(|v| bytemuck::pod_collect_to_vec(&v))
                .collect();
            wet.try_into().expect("湿レイヤー3枚")
        })
        .wait()
    }

    pub fn import_wet(&mut self, wet: &[Vec<f32>; TEX_KINDS]) -> Result<(), String> {
        let expected = self.spec.texels() * 4;
        if let Some(bad) = wet.iter().find(|v| v.len() != expected) {
            return Err(format!(
                "湿レイヤーのサイズが不正です({} ≠ {expected})",
                bad.len()
            ));
        }
        for (kind, data) in wet.iter().enumerate() {
            self.write_texture(
                &self.textures[kind][0],
                0,
                RGBA32,
                bytemuck::cast_slice(data),
            );
        }
        self.current = 0;
        self.mark_tiles_dirty();
        Ok(())
    }

    pub fn write_line(&self, target: lineart::LineLayer, data: &[f32]) -> Result<(), String> {
        if data.len() != self.spec.render_texels() {
            return Err("線画のサイズが不正です".to_owned());
        }
        self.rec(|j| j.write_line(target, data));
        self.write_texture(
            &self.line_textures[target.index()],
            0,
            R32,
            bytemuck::cast_slice(data),
        );
        Ok(())
    }

    /// 現行パレットは呼び出し側が [`GpuCanvas::set_palette`] で整える
    pub fn import_state(&mut self, work: &WorkTextures, layers: LayerStack) -> Result<(), String> {
        // スライス数を超える書き込みは検証エラーになるので、書き始める前に弾く
        if work.dried.len() != layers.len() {
            return Err(format!(
                "作品データの乾燥レイヤーの枚数が層の構成と一致しません({} != {})",
                work.dried.len(),
                layers.len()
            ));
        }
        if work.base.is_some() != layers.has_base() {
            return Err("作品データの下地の有無が層の構成と一致しません".to_owned());
        }
        let texels = self.spec.texels();
        self.import_wet(&work.wet)?;

        for (slot, data) in work.dried.iter().enumerate() {
            if data.len() != texels * 4 {
                return Err("作品データの乾燥レイヤーのサイズが不正です".to_owned());
            }
            self.write_texture(
                &self.dried_texture,
                slot as u32,
                RGBA32,
                bytemuck::cast_slice(data),
            );
        }

        for i in 0..3 {
            if work.lines[i].len() != self.spec.render_texels() {
                return Err("作品データの線画のサイズが不正です".to_owned());
            }
            self.write_texture(
                &self.line_textures[i],
                0,
                R32,
                bytemuck::cast_slice(&work.lines[i]),
            );
        }

        if let Some(base) = &work.base {
            let slice_len = self.spec.render_texels() * 4;
            if base.len() != BASE_SLICES * slice_len {
                return Err("作品データの下地のサイズが不正です".to_owned());
            }
            for (slice, data) in base.chunks_exact(slice_len).enumerate() {
                self.write_texture(
                    &self.base_texture,
                    slice as u32,
                    RGBA16,
                    bytemuck::cast_slice(data),
                );
            }
        }
        for (slot, palette) in layers.palettes().iter().enumerate() {
            self.write_layer_mix(slot, &mix::palette_data(palette));
        }
        self.layers = layers;
        self.sync_layers();
        Ok(())
    }

    /// シミュ幅・レンダ幅とも 64 の倍数(CanvasSpec::validate)なので、行のパディングは生じない
    fn copy_texture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        base_layer: u32,
        texel_bytes: u32,
    ) -> wgpu::Buffer {
        let extent = slice_extent(texture);
        let bytes_per_row = extent.width * texel_bytes;
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("work_texture_readback"),
            size: (bytes_per_row * extent.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: base_layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            extent,
        );
        staging
    }

    fn write_texture(
        &self,
        texture: &wgpu::Texture,
        base_layer: u32,
        texel_bytes: u32,
        data: &[u8],
    ) {
        let extent = slice_extent(texture);
        let bytes_per_row = extent.width * texel_bytes;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: base_layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
            extent,
        );
    }
}

fn slice_extent(texture: &wgpu::Texture) -> wgpu::Extent3d {
    wgpu::Extent3d {
        depth_or_array_layers: 1,
        ..texture.size()
    }
}
