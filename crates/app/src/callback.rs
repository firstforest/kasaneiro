//! egui の描画に、描画エンジン(`gpu`)のキャンバスを差し込む。絵を出すだけで、時間は進めない。

use crate::{Surface, surface_canvas};
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, wgpu};
use gpu::GpuCanvas;

/// 混色皿のキャンバス。callback_resources に本体の [`GpuCanvas`] と別の型で置くための包み
pub(crate) struct MixCanvas(pub(crate) GpuCanvas);

pub(crate) struct DrawCallback(pub(crate) Surface);

impl egui_wgpu::CallbackTrait for DrawCallback {
    /// egui-wgpu がビューポートをコールバック矩形に設定済み
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        if let Some(canvas) = surface_canvas(callback_resources, self.0) {
            canvas.draw(render_pass);
        }
    }
}
