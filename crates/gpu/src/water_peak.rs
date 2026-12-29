use super::GpuCanvas;
use crate::readback::Readback;

/// waterpeak.wgsl の1スレッドが見る範囲の一辺 × 1 workgroup のスレッド数の一辺
const WORKGROUP_TEXELS: u32 = 8 * 8;
const PEAK_SIZE: u64 = size_of::<f32>() as u64;

impl GpuCanvas {
    /// 濡れているセルの中でいちばん高い水位。絵は変えないので記録には残さない
    pub fn begin_read_water_peak(&self) -> Result<Readback<f32>, String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let peak = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water_peak"),
            size: PEAK_SIZE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water_peak_readback"),
            size: PEAK_SIZE,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water_peak_bg"),
            layout: &self.water_peak_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &self.sim_views[0][self.live_side(0)],
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: peak.as_entire_binding(),
                },
            ],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("water_peak"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water_peak"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipelines.compute("waterpeak.wgsl"));
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(
                self.spec.width.div_ceil(WORKGROUP_TEXELS),
                self.spec.height.div_ceil(WORKGROUP_TEXELS),
                1,
            );
        }
        encoder.copy_buffer_to_buffer(&peak, 0, &staging, 0, PEAK_SIZE);
        self.queue.submit([encoder.finish()]);
        Ok(Readback::begin(&self.device, vec![staging], |blobs| {
            bytemuck::pod_read_unaligned(&blobs[0])
        }))
    }
}
