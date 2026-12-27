#![allow(dead_code, unused_imports)] // テストファイルごとに使う部品が違う

use eframe::egui_wgpu;
pub(crate) use test_engine::*;

pub(crate) fn render_state() -> egui_wgpu::RenderState {
    let gpu = test_gpu();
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
    test_gpu()
        .device
        .poll(egui_wgpu::wgpu::PollType::wait_indefinitely())
        .expect("GPU の完了待ち");
}
