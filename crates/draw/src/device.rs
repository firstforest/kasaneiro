use gpu::wgpu;
use studio::GpuHandles;

/// アプリの画面と同じく sRGB でない形式にする。sRGB にすると同じ絵が明るく写る
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub fn open_gpu() -> Result<GpuHandles, String> {
    pollster::block_on(async {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("GPU が見つかりません: {e}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("draw"),
                required_features: adapter.features() & wgpu::Features::CLEAR_TEXTURE,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("GPU を使えません: {e}"))?;
        println!("GPU: {}", adapter.get_info().name);
        Ok(GpuHandles {
            device,
            queue,
            target_format: TARGET_FORMAT,
            shader_dir: store::assets::shader_dir(),
        })
    })
}
