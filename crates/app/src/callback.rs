//! egui の描画に、描画エンジン(`gpu`)のキャンバスを差し込む。

use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, wgpu};
use gpu::{Frame, GpuCanvas};

/// 混色皿のキャンバス。callback_resources に本体の [`GpuCanvas`] と別の型で置くための包み
pub(crate) struct MixCanvas(pub(crate) GpuCanvas);

pub(crate) struct CanvasCallback(pub(crate) Frame);

impl egui_wgpu::CallbackTrait for CanvasCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(canvas) = callback_resources.get_mut::<GpuCanvas>() {
            // 前のフレームの読み戻しのコピーは submit 済み
            canvas.poll_brush();
            canvas.encode_frame(egui_encoder, &self.0);
        }
        Vec::new()
    }

    /// egui-wgpu がビューポートをコールバック矩形に設定済み
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        if let Some(canvas) = callback_resources.get::<GpuCanvas>() {
            canvas.draw(render_pass);
        }
    }
}

/// 混色皿の1フレーム分。`brush.set` は使わない(筆の置き換えは本体のキャンバスが受け持つ)
pub(crate) struct MixCallback(pub(crate) Frame);

impl egui_wgpu::CallbackTrait for MixCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let brush_ran = callback_resources
            .get_mut::<MixCanvas>()
            .is_some_and(|mix| mix.0.encode_frame(egui_encoder, &self.0));
        // 筆のバッファは本体と共有しているので、読み戻しは本体の側で積む(本体のコールバックは
        // 右パネルの皿より後に積まれるので、同じフレームの本体の encode_frame が読み戻す)
        if brush_ran && let Some(canvas) = callback_resources.get_mut::<GpuCanvas>() {
            canvas.brush_touched_elsewhere();
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        if let Some(MixCanvas(canvas)) = callback_resources.get::<MixCanvas>() {
            canvas.draw(render_pass);
        }
    }
}
