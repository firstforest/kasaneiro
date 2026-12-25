#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;
#[cfg(not(target_arch = "wasm32"))]
use kasaneiro::{app, assets};

#[cfg(not(target_arch = "wasm32"))]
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
        Box::new(|cc| {
            #[cfg(target_os = "macos")]
            app::mac_pen::install();
            let app = app::PaintApp::with_capture(cc, capture_dir);
            Ok(Box::new(match kasaneiro::usage::dir_if_enabled() {
                Some(dir) => app.with_usage_log(dir, kasaneiro::usage::build_id()),
                None => app,
            }))
        }),
    )
}

/// Web 版の入口(trunk が index.html の `<canvas id="kasaneiro">` へ起動する)。
/// 水彩計算は compute シェーダーなので WebGPU だけを使い、WebGL には落とさない
#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    let mut wgpu_options = wgpu_options();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = eframe::egui_wgpu::wgpu::Backends::BROWSER_WEBGPU;
    }
    let web_options = eframe::WebOptions {
        wgpu_options,
        ..Default::default()
    };
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .expect("document がありません");
        let canvas = document
            .get_element_by_id("kasaneiro")
            .expect("canvas#kasaneiro がありません")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#kasaneiro が canvas ではありません");
        kasaneiro::app::web_pen::install(&canvas);
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                web_options,
                Box::new(|cc| Ok(Box::new(kasaneiro::app::PaintApp::new(cc)))),
            )
            .await;
        if let Err(e) = result {
            log::error!("起動に失敗: {e:?}");
            if let Some(el) = document.get_element_by_id("status") {
                el.set_text_content(Some(&format!("起動に失敗しました: {e:?}")));
            }
        }
    });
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
