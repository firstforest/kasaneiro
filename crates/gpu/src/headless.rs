//! ウィンドウなしでキャンバスを駆動する(e2e テスト用)。各操作はアプリの同名操作と同じ経路を通る。
//! wgpu の Device / Queue は呼び出し側が用意する。

use crate::{Frame, GpuCanvas, ViewUniform, WorkTextures};
use ::brush::Splat;
use ::brush::load::{BrushClock, BrushFrame, BrushLoad};
use ::tool::WetTool;
use canvas::CanvasSpec;
use lineart::LineLayer;
use lineart::LineTransform;
use params::SimParams;
use pigment::Palette;
use std::path::PathBuf;

/// 表示先フォーマット。スナップショットはこれに合わせて sRGB で焼かれる(画面と同じ見た目)
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// [`HeadlessCanvas::line_stroke`] が1フレームに渡す splat 数(ペンを速めに動かしたときの1フレーム分)
pub const LINE_FRAME_SPLATS: usize = 32;

pub struct HeadlessCanvas {
    canvas: GpuCanvas,
    palette: Palette,
    /// 記録を流し込む側が顔料スロットとツールを上書きする
    pub params: SimParams,
    /// headless は1フレーム=1刻み(1/60 秒)で、アプリの既定(速度倍率 1)と同じ進み方になる
    pub steps_per_frame: u32,
    /// 腹から穂先へ補充する時間(アプリと同じく、塗るフレームでまとめて渡す)
    brush_clock: BrushClock,
}

impl HeadlessCanvas {
    /// WGSL は `shader_dir` から読む
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        shader_dir: PathBuf,
        spec: CanvasSpec,
    ) -> Result<Self, String> {
        Self::with_format(device, queue, shader_dir, spec, TARGET_FORMAT)
    }

    /// 表示先フォーマットを指定して作る。スナップショットの見た目(sRGB かどうか)がこれで決まるので、
    /// アプリの画面と同じ色で焼きたいときはアプリの表示先フォーマットを渡す
    pub fn with_format(
        device: wgpu::Device,
        queue: wgpu::Queue,
        shader_dir: PathBuf,
        spec: CanvasSpec,
        format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        spec.validate()?;
        let mut canvas = GpuCanvas::new(device, queue, format, shader_dir, spec);
        canvas.rebuild_pipelines()?;
        Ok(Self::from_canvas(canvas))
    }

    /// `compiled` と同じシェーダーのまま、寸法 `spec` の白紙を作る
    pub fn new_reusing_pipelines(
        device: wgpu::Device,
        queue: wgpu::Queue,
        shader_dir: PathBuf,
        spec: CanvasSpec,
        compiled: &Self,
    ) -> Result<Self, String> {
        spec.validate()?;
        let mut canvas = GpuCanvas::new(device, queue, TARGET_FORMAT, shader_dir, spec);
        canvas.reuse_pipelines_from(&compiled.canvas);
        Ok(Self::from_canvas(canvas))
    }

    fn from_canvas(mut canvas: GpuCanvas) -> Self {
        let palette = Palette::default_palette();
        canvas.set_palette(&palette);
        Self {
            canvas,
            palette,
            params: SimParams::default(),
            steps_per_frame: 1,
            brush_clock: BrushClock::default(),
        }
    }

    pub fn spec(&self) -> CanvasSpec {
        self.canvas.spec()
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.canvas.set_palette(&palette);
        self.palette = palette;
    }

    /// 筆の中身への指示と splat を注入してから steps_per_frame ステップ進める
    pub fn frame(&mut self, splats: Vec<Splat>, mut brush: BrushFrame) {
        self.brush_clock.tick(1);
        if self.params.tool == WetTool::Paint.gpu_id() && !splats.is_empty() {
            brush.dt = self.brush_clock.take();
        }
        let frame = Frame {
            params: self.params,
            splats,
            sim_steps: self.steps_per_frame,
            line_target: None,
            view: ViewUniform::default(),
            brush,
        };
        self.canvas.step(&frame);
        self.canvas.poll_brush();
    }

    /// いまの状態を起点に、制作過程の記録(`journal` crate)を始める
    pub fn start_journal(&mut self) -> Result<(), String> {
        let brush = self.brush_load()?;
        self.canvas.start_journal(&self.palette, brush, false);
        Ok(())
    }

    /// ここまでの制作過程の記録。記録していなければ None
    pub fn journal_bytes(&self) -> Option<Vec<u8>> {
        self.canvas.journal_bytes()
    }

    /// 組み立て済みの1フレームをそのまま流す(制作過程の記録の再生)
    pub(crate) fn raw_frame(&mut self, frame: &Frame) {
        self.canvas.step(frame);
        self.canvas.poll_brush();
    }

    /// 制作過程の記録の再生が操作を直接流す
    pub(crate) fn gpu(&mut self) -> &mut GpuCanvas {
        &mut self.canvas
    }

    /// アプリのライブ描画と同じ経路。ペンは描き始めに下地を複製し、`splats` を [`LINE_FRAME_SPLATS`] 個ずつの
    /// フレームに分けて線画パスへ流す。シミュは進めない(sim_steps = 0)
    pub fn line_stroke(&mut self, target: LineLayer, params: &SimParams, splats: &[Splat]) {
        if target == LineLayer::Pen {
            self.canvas.snapshot_pen_base();
        }
        for chunk in splats.chunks(LINE_FRAME_SPLATS) {
            let frame = Frame {
                params: *params,
                splats: chunk.to_vec(),
                sim_steps: 0,
                line_target: Some(target),
                view: ViewUniform::default(),
                brush: BrushFrame::default(),
            };
            self.canvas.step(&frame);
        }
    }

    /// アプリの線画の Undo と同じ経路
    pub fn redraw_lines(
        &mut self,
        target: LineLayer,
        strokes: &[(SimParams, Vec<Splat>)],
    ) -> Result<(), String> {
        self.canvas.clear_line(target);
        for (params, splats) in strokes {
            self.canvas.rasterize_line(target, params, splats)?;
        }
        Ok(())
    }

    /// アプリの線画の Undo/Redo の引き直しと同じ経路
    pub fn transform_line(
        &mut self,
        target: LineLayer,
        transform: &LineTransform,
    ) -> Result<(), String> {
        self.canvas.transform_line(target, transform)
    }

    /// アプリの範囲選択と同じ経路: 元の絵を1回だけ複製し、行き先が変わるたびに複製から作り直す
    pub fn preview_line_transform(
        &mut self,
        target: LineLayer,
        steps: &[LineTransform],
    ) -> Result<(), String> {
        self.canvas.snapshot_line_base(target);
        for step in steps {
            self.canvas.apply_line_transform(target, step)?;
        }
        Ok(())
    }

    /// 複製した元の絵へ戻す(アプリの取り消しと同じ経路)
    pub fn cancel_line_transform(&mut self, target: LineLayer) {
        self.canvas.restore_line_base(target);
    }

    /// 線画パスを splat の足跡の範囲でなく全面で回す(範囲を絞っても同じ線になるかの検査・計測用)
    pub fn set_line_full_dispatch(&mut self, on: bool) {
        self.canvas.line_full_dispatch = on;
    }

    /// レンダ格子、行連続
    pub fn read_line(&self, target: LineLayer) -> Result<Vec<f32>, String> {
        self.canvas.read_line(target)
    }

    /// GPU の完了を待った最新の値
    pub fn brush_load(&mut self) -> Result<BrushLoad, String> {
        self.canvas.sync_brush()
    }

    pub fn idle(&mut self, frames: u32) {
        for _ in 0..frames {
            self.frame(Vec::new(), BrushFrame::default());
        }
    }

    pub fn bake_dry(&mut self) -> Result<(), String> {
        self.canvas.bake_dry(&self.palette)
    }

    /// 下から `count` 枚の乾燥レイヤーを下地に焼き固める
    pub fn merge_into_base(&mut self, count: usize) -> Result<(), String> {
        self.canvas.merge_into_base(count)
    }

    /// 水だけ除き、浮遊顔料をその場で沈着させる
    pub fn fast_dry(&mut self) -> Result<(), String> {
        self.canvas.fast_dry()
    }

    /// 下から `k` 番目の乾燥レイヤー
    pub fn set_layer_density(&mut self, k: usize, density: f32) {
        self.canvas.set_layer_density(k, density);
    }

    pub fn layer_count(&self) -> usize {
        self.canvas.layers().len()
    }

    pub fn export_state(&self) -> Result<WorkTextures, String> {
        self.canvas.export_state()
    }

    pub fn encode_work(&self) -> Result<Vec<u8>, String> {
        let file = work::WorkFile {
            canvas: self.canvas.spec(),
            params: self.params,
            palette: self.palette.clone(),
            layers: self.canvas.layers().clone(),
            textures: self.export_state()?,
        };
        work::encode(&file)
    }

    /// 作品の仕様がこのキャンバスと違えば Err
    pub fn load_work(&mut self, bytes: &[u8]) -> Result<(), String> {
        let file = work::decode(bytes)?;
        if file.canvas != self.canvas.spec() {
            return Err(format!(
                "作品の仕様 {} がキャンバス {} と違います",
                file.canvas.label(),
                self.canvas.spec().label()
            ));
        }
        self.canvas.import_state(&file.textures, file.layers)?;
        self.set_palette(file.palette);
        self.params = file.params;
        Ok(())
    }

    /// 読み戻しなし。表示コストの計測用。完了を待つなら [`Self::wait_idle`]
    pub fn render_display(&self) -> Result<(), String> {
        self.canvas.render_offscreen()
    }

    /// 読み戻しなし。焼き直しコストの計測用。完了を待つなら [`Self::wait_idle`]
    pub fn render_dried_cache(&self) -> Result<(), String> {
        self.canvas.render_dried_cache()
    }

    /// ping-pong の2枚が食い違っているテクセル数([水, 浮遊, 沈着])
    pub fn pingpong_mismatch(&self) -> Result<[usize; 3], String> {
        self.canvas.pingpong_mismatch()
    }

    pub fn wait_idle(&self) {
        self.canvas.wait_idle();
    }

    /// 混色皿の保存と同じ経路
    pub fn export_wet(&self) -> Result<[Vec<f32>; 3], String> {
        self.canvas.export_wet()
    }

    /// 混色皿の復元と同じ経路
    pub fn import_wet(&mut self, wet: &[Vec<f32>; 3]) -> Result<(), String> {
        self.canvas.import_wet(wet)
    }

    /// アプリの PNG 書き出しと同じ画像(レンダ格子の解像度、全体・無回転)
    pub fn export_image(&self) -> Result<Image, String> {
        let rgba = self.canvas.export_image(&ViewUniform::default())?;
        let spec = self.canvas.spec();
        Ok(Image {
            width: spec.render_width,
            height: spec.render_height,
            rgba,
        })
    }

    /// シミュ格子の解像度
    pub fn snapshot(&self) -> Result<Image, String> {
        let rgba = self.canvas.snapshot(&ViewUniform::default())?;
        let spec = self.canvas.spec();
        Ok(Image {
            width: spec.width,
            height: spec.height,
            rgba,
        })
    }
}

/// frame() は完了を待たないので未完了の処理が積み残りうる。wgpu は Queue の破棄時に完了を
/// 最大 6.3 秒しか待たず、超えると panic するため、破棄の前に待ち切る
impl Drop for HeadlessCanvas {
    fn drop(&mut self) {
        self.wait_idle();
    }
}

/// sRGB の RGBA8、行連続
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// 0..1、sRGB のまま
    pub fn rgb(&self, x: u32, y: u32) -> [f32; 3] {
        let i = ((y * self.width + x) * 4) as usize;
        [0, 1, 2].map(|c| self.rgba[i + c] as f32 / 255.0)
    }

    /// 矩形 [x0, x1) × [y0, y1) の平均 RGB(0..1)
    pub fn mean_rgb(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> [f32; 3] {
        let mut sum = [0.0f32; 3];
        let mut n = 0.0;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = self.rgb(x, y);
                for c in 0..3 {
                    sum[c] += p[c];
                }
                n += 1.0;
            }
        }
        sum.map(|s| s / n)
    }
}
