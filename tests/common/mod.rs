#![allow(dead_code, unused_imports)] // テストファイルごとに使う部品が違う

use eframe::egui_wgpu::{self, wgpu};
use std::sync::OnceLock;
pub(crate) use test_engine::*;

/// 計算も描画もせず、読み戻すと 0 が返る GPU。GPU の無い環境でも作れる
pub(crate) fn dummy_gpu() -> &'static TestGpu {
    static SHARED: OnceLock<TestGpu> = OnceLock::new();
    SHARED.get_or_init(|| {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::NOOP;
        descriptor.backend_options.noop.enable = true;
        open_first(wgpu::Instance::new(descriptor))
    })
}

fn open_first(instance: wgpu::Instance) -> TestGpu {
    pollster::block_on(async {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .expect("ダミーの GPU");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits {
                    max_texture_dimension_2d: 8192,
                    ..wgpu::Limits::default()
                },
                ..Default::default()
            })
            .await
            .expect("ダミーの GPU");
        TestGpu {
            instance,
            adapter,
            device,
            queue,
        }
    })
}

pub(crate) fn render_state() -> egui_wgpu::RenderState {
    render_state_on(test_gpu())
}

pub(crate) fn render_state_on(gpu: &TestGpu) -> egui_wgpu::RenderState {
    egui_kittest::wgpu::create_render_state(
        egui_wgpu::WgpuSetup::Existing(egui_wgpu::WgpuSetupExisting {
            instance: gpu.instance.clone(),
            adapter: gpu.adapter.clone(),
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
        }),
        egui_wgpu::RendererOptions::PREDICTABLE,
    )
}

pub(crate) fn wait_for_gpu() {
    wait_for(test_gpu());
}

pub(crate) fn wait_for(gpu: &TestGpu) {
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU の完了待ち");
}
