//! egui の描画に、描画エンジン(`gpu`)のキャンバスを差し込む。絵を出すだけで、時間は進めない。

use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, wgpu};
use studio::SharedCanvas;

pub(crate) struct DrawCallback(pub(crate) SharedCanvas);

impl egui_wgpu::CallbackTrait for DrawCallback {
    /// egui-wgpu がビューポートをコールバック矩形に設定済み
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        _callback_resources: &CallbackResources,
    ) {
        self.0.read().unwrap().draw(render_pass);
    }
}
