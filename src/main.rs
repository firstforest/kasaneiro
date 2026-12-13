#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use kasaneiro::{app, assets};

fn main() -> eframe::Result {
    let capture_dir = kasaneiro::capture::dir_from_args();
    kasaneiro::capture::init_logging(capture_dir.as_deref());
    if let Some(dir) = &capture_dir {
        eprintln!("解析用に記録中: {}", dir.display());
    }

    // ストア読込より前に呼ぶ(配布ビルドの初回起動で既定の顔料・パレット等を exe 隣へ書き出す)
    assets::seed_default_assets();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        viewport: egui::ViewportBuilder::default()
            .with_title("かさねいろ")
            .with_inner_size([1100.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        kasaneiro::APP_ID,
        options,
        Box::new(|cc| Ok(Box::new(app::PaintApp::with_capture(cc, capture_dir)))),
    )
}

/// アダプタが対応していれば `CLEAR_TEXTURE` を要求する。非対応なら要求せず、
/// zero_textures はゼロ埋めの write_texture で代替する(起動は妨げない)
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, wgpu};
    let mut config = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        let base = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut desc = base(adapter);
            desc.required_features |= adapter.features() & wgpu::Features::CLEAR_TEXTURE;
            desc
        });
    }
    config
}
