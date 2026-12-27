use ::tool::WetTool;
use brush::load::BrushFrame;
use canvas::CanvasSpec;
use gpu::headless::{HeadlessCanvas, Image};
use gpu::wgpu;
use replay::{Player, RecordedStroke, Recording, TimedPoint};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct TestGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// テストごとに Device を作ると、並列実行で Device の作成と別スレッドの終了が重なったとき、
/// NVIDIA の Vulkan ドライバの中でデッドロックしてテストが止まるので、プロセス全体で1つを使い回す
pub fn test_gpu() -> &'static TestGpu {
    static SHARED: OnceLock<TestGpu> = OnceLock::new();
    SHARED.get_or_init(|| pollster::block_on(open_gpu()))
}

pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// 流体シミュレーションは CPU アダプタでは数十倍遅いので実 GPU を選ぶ。
/// `KASANEIRO_TEST_ADAPTER=cpu` で CPU を優先する
async fn open_gpu() -> TestGpu {
    let mut backends =
        wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY | wgpu::Backends::GL);
    backends.remove(wgpu::Backends::BROWSER_WEBGPU);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
    });
    let prefer_cpu = std::env::var("KASANEIRO_TEST_ADAPTER").is_ok_and(|v| v == "cpu");
    let adapter = instance
        .enumerate_adapters(backends)
        .await
        .into_iter()
        .min_by_key(|a| match a.get_info().device_type {
            wgpu::DeviceType::Cpu if prefer_cpu => 0,
            wgpu::DeviceType::DiscreteGpu => 1,
            wgpu::DeviceType::IntegratedGpu => 2,
            wgpu::DeviceType::VirtualGpu => 3,
            wgpu::DeviceType::Other => 4,
            wgpu::DeviceType::Cpu => 5,
        })
        .expect("GPU が見つからない(GPU の要らないテストは mise run test:unit)");
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("test"),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: 8192,
                ..wgpu::Limits::default()
            },
            ..Default::default()
        })
        .await
        .expect("GPU を使えない");
    TestGpu {
        instance,
        adapter,
        device,
        queue,
    }
}

pub fn canvas() -> HeadlessCanvas {
    canvas_with(CanvasSpec::square(512))
}

pub fn canvas_with(spec: CanvasSpec) -> HeadlessCanvas {
    let gpu = test_gpu();
    HeadlessCanvas::new(
        gpu.device.clone(),
        gpu.queue.clone(),
        store::assets::shader_dir(),
        spec,
    )
    .expect("シェーダーのビルドに失敗")
}

pub const PORTRAIT: CanvasSpec = CanvasSpec::same_grid(256, 384);

/// `CARGO_TARGET_TMPDIR` は lib では使えない
pub fn e2e_dir() -> PathBuf {
    store::assets::base_dir().join("target/tmp/e2e")
}

pub fn save(image: &Image, name: &str) -> PathBuf {
    let path = e2e_dir().join(format!("{name}.png"));
    save_png(image, &path, None);
    path
}

pub fn save_png(image: &Image, path: &Path, pixels_per_meter: Option<u32>) {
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

pub trait Play {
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

pub fn hstroke(
    tool: WetTool,
    channel: u32,
    x0: f32,
    x1: f32,
    y: f32,
    start_frame: u32,
) -> RecordedStroke {
    stroke(tool, channel, [x0, y], [x1, y], start_frame)
}

pub fn stroke(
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

pub fn recording(strokes: Vec<RecordedStroke>) -> Recording {
    Recording { strokes }
}

pub fn hsv(rgb: [f32; 3]) -> (f32, f32, f32) {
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

pub fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

pub fn lightness(rgb: [f32; 3]) -> f32 {
    (rgb[0] + rgb[1] + rgb[2]) / 3.0
}
