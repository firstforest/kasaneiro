//! e2e テストの共通部品: テスト用 GPU の用意、記録の組み立て、色の指標。
#![allow(dead_code)] // テストファイルごとに使う部品が違う

use ::tool::WetTool;
use brush::load::BrushFrame;
use canvas::CanvasSpec;
use eframe::egui::mutex::RwLock;
use eframe::egui_wgpu;
use kasaneiro::headless::{HeadlessCanvas, Image};
use replay::{Player, RecordedStroke, Recording, TimedPoint};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// テスト用の wgpu render state(ウィンドウなし)。
///
/// Adapter・Device・Queue はテストのプロセス全体で1つを使い回し、egui の Renderer だけ呼ぶたびに作る
/// (`PaintApp` が Renderer の callback_resources に自分の GpuCanvas を入れるので、並列のテスト間で
/// 共有できない)。テストごとに Device を作ると、並列実行で「あるテストの Device 作成」と「終えた
/// 別テストのスレッド終了」が重なったとき NVIDIA の Vulkan ドライバの中でデッドロックし、
/// テストのプロセスが止まる(ドライバのロックと OS のローダーロックを逆順で取り合う)。
pub(crate) fn render_state() -> egui_wgpu::RenderState {
    let shared = shared_render_state();
    let renderer = egui_wgpu::Renderer::new(
        &shared.device,
        shared.target_format,
        egui_wgpu::RendererOptions::PREDICTABLE,
    );
    egui_wgpu::RenderState {
        renderer: Arc::new(RwLock::new(renderer)),
        ..shared.clone()
    }
}

fn shared_render_state() -> &'static egui_wgpu::RenderState {
    static SHARED: OnceLock<egui_wgpu::RenderState> = OnceLock::new();
    SHARED.get_or_init(create_render_state)
}

pub(crate) fn wait_for_gpu() {
    shared_render_state()
        .device
        .poll(egui_wgpu::wgpu::PollType::wait_indefinitely())
        .expect("GPU の完了待ち");
}

/// egui_kittest の既定セットアップは CPU アダプタ(Windows では DX12 WARP)を優先するが、
/// 流体シミュレーションを CPU で回すと e2e が数十倍遅くなるので実 GPU を選ぶ。
/// `KASANEIRO_TEST_ADAPTER=cpu` で既定(ソフトウェアラスタライザ優先)に戻せる
fn create_render_state() -> egui_wgpu::RenderState {
    let mut setup = egui_kittest::wgpu::default_wgpu_setup();
    let use_cpu = std::env::var("KASANEIRO_TEST_ADAPTER").is_ok_and(|v| v == "cpu");
    if let egui_wgpu::WgpuSetup::CreateNew(create) = &mut setup
        && !use_cpu
    {
        create.native_adapter_selector = Some(std::sync::Arc::new(|adapters, _surface| {
            adapters
                .iter()
                .min_by_key(|a| match a.get_info().device_type {
                    egui_wgpu::wgpu::DeviceType::DiscreteGpu => 0,
                    egui_wgpu::wgpu::DeviceType::IntegratedGpu => 1,
                    egui_wgpu::wgpu::DeviceType::VirtualGpu => 2,
                    egui_wgpu::wgpu::DeviceType::Other => 3,
                    egui_wgpu::wgpu::DeviceType::Cpu => 4,
                })
                .cloned()
                .ok_or_else(|| "wgpu アダプタが見つからない".to_owned())
        }));
    }
    egui_kittest::wgpu::create_render_state(setup, egui_wgpu::RendererOptions::PREDICTABLE)
}

/// 既定パレット・既定パラメータの 512² 白紙キャンバス
pub(crate) fn canvas() -> HeadlessCanvas {
    canvas_with(CanvasSpec::square(512))
}

pub(crate) fn canvas_with(spec: CanvasSpec) -> HeadlessCanvas {
    static COMPILED: OnceLock<Mutex<HeadlessCanvas>> = OnceLock::new();
    let rs = shared_render_state();
    let (device, queue) = (rs.device.clone(), rs.queue.clone());
    let shader_dir = store::assets::shader_dir();
    let compiled = COMPILED.get_or_init(|| {
        let smallest = CanvasSpec::square(512);
        HeadlessCanvas::new(device.clone(), queue.clone(), shader_dir.clone(), smallest)
            .expect("シェーダーのビルドに失敗")
            .into()
    });
    HeadlessCanvas::new_reusing_pipelines(
        device,
        queue,
        shader_dir,
        spec,
        &compiled.lock().unwrap(),
    )
    .expect("キャンバスを作れない")
}

/// 長方形キャンバスの検査に使う縦長の寸法(横 16 タイル × 縦 24 タイル)
pub(crate) const PORTRAIT: CanvasSpec = CanvasSpec::same_grid(256, 384);

/// 結果画像の書き出し先(target/e2e/<name>.png)。指標が外れたとき目で確かめる用
pub(crate) fn save(image: &Image, name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("e2e")
        .join(format!("{name}.png"));
    save_png(image, &path, None);
    path
}

pub(crate) fn save_png(image: &Image, path: &Path, pixels_per_meter: Option<u32>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    store::export::save_png(
        path,
        image.width,
        image.height,
        &image.rgba,
        pixels_per_meter,
    )
    .expect("PNG 書き出し");
}

/// 再生が終わらない記録(壊れたフレーム番号など)でテストが止まらないための上限
const MAX_REPLAY_FRAMES: u32 = 100_000;

/// ストローク記録を最後まで流す
pub(crate) trait Play {
    /// 進めたフレーム数を返す
    fn play(&mut self, recording: Recording) -> u32;
}

impl Play for HeadlessCanvas {
    fn play(&mut self, recording: Recording) -> u32 {
        let mut player = Player::new(recording);
        for n in 1..=MAX_REPLAY_FRAMES {
            let mut splats = Vec::new();
            let mut brush = BrushFrame::default();
            let more = player.advance(&mut self.params, &mut splats, &mut brush);
            self.frame(splats, brush);
            if !more {
                return n;
            }
        }
        panic!("記録の再生が {MAX_REPLAY_FRAMES} フレームで終わりません");
    }
}

/// (x0, y) から (x1, y) へ水平に引く1ストローク([`stroke`] と同じテンポ)
pub(crate) fn hstroke(
    tool: WetTool,
    channel: u32,
    x0: f32,
    x1: f32,
    y: f32,
    start_frame: u32,
) -> RecordedStroke {
    stroke(tool, channel, [x0, y], [x1, y], start_frame)
}

/// a から b へ直線に引く1ストローク(2フレームごとに 10.8 テクセル = 記録済みストロークと同じテンポ)
pub(crate) fn stroke(
    tool: WetTool,
    channel: u32,
    a: [f32; 2],
    b: [f32; 2],
    start_frame: u32,
) -> RecordedStroke {
    const STEP: f32 = 10.8;
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let n = (len / STEP).ceil().max(1.0) as u32;
    let points = (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            TimedPoint {
                frame: start_frame + i * 2,
                pos: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
                pressure: 1.0,
            }
        })
        .collect();
    RecordedStroke {
        channel,
        tool: tool.gpu_id(),
        load: None,
        points,
    }
}

pub(crate) fn recording(strokes: Vec<RecordedStroke>) -> Recording {
    Recording { strokes }
}

/// sRGB → (色相 0..360°, 彩度 0..1, 明度 0..1)。HSV で十分(色名の帯で判定するため)
pub(crate) fn hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max <= f32::EPSILON { 0.0 } else { d / max };
    (h, s, max)
}

/// 2色の差(RGB ユークリッド距離、0..√3)
pub(crate) fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// 明るさ(RGB 平均)
pub(crate) fn lightness(rgb: [f32; 3]) -> f32 {
    (rgb[0] + rgb[1] + rgb[2]) / 3.0
}
