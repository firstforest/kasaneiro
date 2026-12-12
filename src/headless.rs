//! ウィンドウなしでキャンバスを駆動する(e2e テスト用)。
//!
//! アプリの「ストローク再生」(H5)と同じ経路をたどる: [`Player`] が記録時のテンポで splat を出し、
//! [`GpuCanvas::encode_frame`] がフレームごとに splat 注入とシミュレーションを積む。
//! 結果は [`GpuCanvas::snapshot`](display.wgsl で焼いた見た目、シミュ格子)か、アプリの PNG 書き出しと
//! 同じ [`GpuCanvas::export_image`](レンダ格子)として読み戻す。
//! wgpu の Device / Queue は呼び出し側が用意する(テストでは egui_kittest の render state を借りる)。

use crate::gpu::hot_reload::shader_dir;
use crate::gpu::{CanvasCallback, DriedLayer, GpuCanvas, LineTarget, ViewUniform, WorkTextures};
use crate::replay::{Player, Recording};
use crate::work;
use eframe::egui_wgpu::wgpu;
use paint_core::load::{BrushClock, BrushFrame, BrushLoad};
use paint_core::sim::{CanvasSpec, LineTransform, SimParams, Splat};
use paint_core::tool::WetTool;
use pigment::Palette;
use std::path::Path;

/// 表示先フォーマット。スナップショットはこれに合わせて sRGB で焼かれる(画面と同じ見た目)
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// 再生が終わらない記録(壊れたフレーム番号など)でテストが止まらないための上限
const MAX_REPLAY_FRAMES: u32 = 100_000;

/// [`HeadlessCanvas::line_stroke`] が1フレームに渡す splat 数(ペンを速めに動かしたときの1フレーム分)
pub const LINE_FRAME_SPLATS: usize = 32;

pub struct HeadlessCanvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    canvas: GpuCanvas,
    palette: Palette,
    /// 毎フレーム GPU へ渡すパラメータ。再生中は Player が顔料スロットとツールを上書きする
    pub params: SimParams,
    /// 1フレームあたりのシミュレーションステップ数。headless は1フレーム=1刻み(1/60 秒)で、
    /// アプリの既定(速度倍率 1)と同じ進み方になる
    pub steps_per_frame: u32,
    /// 腹から穂先へ補充する時間(アプリと同じく、塗るフレームでまとめて渡す)
    brush_clock: BrushClock,
}

impl HeadlessCanvas {
    /// 既定パレット・既定パラメータの白紙キャンバスを作る。WGSL は assets/shaders/ から読む
    /// `spec` は [`CanvasSpec::validate`] を通らなければ Err を返す
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, spec: CanvasSpec) -> Result<Self, String> {
        Self::with_format(device, queue, spec, TARGET_FORMAT)
    }

    /// 表示先フォーマットを指定して作る。スナップショットの見た目(sRGB かどうか)がこれで決まるので、
    /// アプリの画面と同じ色で焼きたいときはアプリの表示先フォーマットを渡す
    pub fn with_format(
        device: wgpu::Device,
        queue: wgpu::Queue,
        spec: CanvasSpec,
        format: wgpu::TextureFormat,
    ) -> Result<Self, String> {
        spec.validate()?;
        let mut canvas = GpuCanvas::new(&device, &queue, format, shader_dir(), spec);
        canvas.rebuild_pipelines(&device)?;
        let palette = Palette::default_palette();
        canvas.set_palette(&queue, &palette);
        Ok(Self {
            device,
            queue,
            canvas,
            palette,
            params: SimParams::default(),
            steps_per_frame: 1,
            brush_clock: BrushClock::default(),
        })
    }

    pub fn spec(&self) -> CanvasSpec {
        self.canvas.spec()
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.canvas.set_palette(&self.queue, &palette);
        self.palette = palette;
    }

    /// 1フレーム進める(筆の中身への指示と splat を注入してから steps_per_frame ステップ)
    pub fn frame(&mut self, splats: Vec<Splat>, mut brush: BrushFrame) {
        self.brush_clock.tick(1);
        if self.params.tool == WetTool::Paint.gpu_id() && !splats.is_empty() {
            brush.dt = self.brush_clock.take();
        }
        let frame = CanvasCallback {
            params: self.params,
            splats,
            sim_steps: self.steps_per_frame,
            line_target: None,
            view: ViewUniform::default(),
            brush,
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("headless_frame"),
            });
        self.canvas.encode_frame(&self.queue, &mut encoder, &frame);
        self.queue.submit([encoder.finish()]);
        self.canvas.poll_brush(&self.device);
    }

    /// いまの状態を起点に、制作過程の記録([`crate::journal`])を始める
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
    pub(crate) fn raw_frame(&mut self, frame: &CanvasCallback) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("headless_raw_frame"),
            });
        self.canvas.encode_frame(&self.queue, &mut encoder, frame);
        self.queue.submit([encoder.finish()]);
        self.canvas.poll_brush(&self.device);
    }

    /// GPU のキャンバスと、その Device / Queue(制作過程の記録の再生が操作を直接流す)
    pub(crate) fn parts(&mut self) -> (&mut GpuCanvas, &wgpu::Device, &wgpu::Queue) {
        (&mut self.canvas, &self.device, &self.queue)
    }

    /// 線画ツールで1ストローク引く(アプリのライブ描画と同じ経路)。ペンは描き始めに下地を複製し、
    /// `splats` を [`LINE_FRAME_SPLATS`] 個ずつのフレームに分けて `params` で線画パスへ流す。
    /// シミュは進めない(sim_steps = 0)
    pub fn line_stroke(&mut self, target: LineTarget, params: &SimParams, splats: &[Splat]) {
        if target == LineTarget::Pen {
            self.canvas.snapshot_pen_base(&self.device, &self.queue);
        }
        for chunk in splats.chunks(LINE_FRAME_SPLATS) {
            let frame = CanvasCallback {
                params: *params,
                splats: chunk.to_vec(),
                sim_steps: 0,
                line_target: Some(target),
                view: ViewUniform::default(),
                brush: BrushFrame::default(),
            };
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("headless_line_frame"),
                });
            self.canvas.encode_frame(&self.queue, &mut encoder, &frame);
            self.queue.submit([encoder.finish()]);
        }
    }

    /// 線画テクスチャ1枚を消して、ストローク群を引き直す(アプリの線画の Undo と同じ経路)
    pub fn redraw_lines(
        &mut self,
        target: LineTarget,
        strokes: &[(SimParams, Vec<Splat>)],
    ) -> Result<(), String> {
        self.canvas.clear_line(&self.device, &self.queue, target);
        for (params, splats) in strokes {
            self.canvas
                .rasterize_line(&self.device, &self.queue, target, params, splats)?;
        }
        Ok(())
    }

    /// 線画1枚に範囲の変形を掛ける(アプリの線画の Undo/Redo の引き直しと同じ経路)
    pub fn transform_line(
        &mut self,
        target: LineTarget,
        transform: &LineTransform,
    ) -> Result<(), String> {
        self.canvas
            .transform_line(&self.device, &self.queue, target, transform)
    }

    /// 範囲をドラッグで動かす途中経過 `steps` を順にプレビューする(アプリの範囲選択と同じ経路:
    /// 元の絵を1回だけ複製し、行き先が変わるたびに複製から作り直す)
    pub fn preview_line_transform(
        &mut self,
        target: LineTarget,
        steps: &[LineTransform],
    ) -> Result<(), String> {
        self.canvas
            .snapshot_line_base(&self.device, &self.queue, target);
        for step in steps {
            self.canvas
                .apply_line_transform(&self.device, &self.queue, target, step)?;
        }
        Ok(())
    }

    /// 範囲の変形のプレビューを捨てて、複製した元の絵へ戻す(アプリの取り消しと同じ経路)
    pub fn cancel_line_transform(&mut self, target: LineTarget) {
        self.canvas
            .restore_line_base(&self.device, &self.queue, target);
    }

    /// 線画パスを splat の足跡の範囲でなく全面で回す(範囲を絞っても同じ線になるかの検査・計測用)
    pub fn set_line_full_dispatch(&mut self, on: bool) {
        self.canvas.line_full_dispatch = on;
    }

    /// 線画テクスチャ1枚(レンダ格子、行連続)
    pub fn read_line(&self, target: LineTarget) -> Result<Vec<f32>, String> {
        self.canvas.read_line(&self.device, &self.queue, target)
    }

    /// 塗る筆の中身(GPU の完了を待った最新の値)
    pub fn brush_load(&mut self) -> Result<BrushLoad, String> {
        self.canvas.sync_brush(&self.device, &self.queue)
    }

    /// 入力なしで `frames` フレーム進める(にじみ・乾燥の経過を待つ)
    pub fn idle(&mut self, frames: u32) {
        for _ in 0..frames {
            self.frame(Vec::new(), BrushFrame::default());
        }
    }

    /// 記録を最後まで再生する。進めたフレーム数を返す
    pub fn play(&mut self, recording: Recording) -> u32 {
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

    /// 「乾かす」: 湿レイヤーを新しい乾燥レイヤーへ焼き込む
    pub fn bake_dry(&mut self) -> Result<(), String> {
        self.canvas
            .bake_dry(&self.device, &self.queue, &self.palette)
    }

    /// 下から `count` 枚の乾燥レイヤーを下地に焼き固める
    pub fn merge_into_base(&mut self, count: usize) -> Result<(), String> {
        self.canvas
            .merge_into_base(&self.device, &self.queue, count)
    }

    /// Fast Dry: 水だけ除き、浮遊顔料をその場で沈着させる
    pub fn fast_dry(&mut self) -> Result<(), String> {
        self.canvas.fast_dry(&self.device, &self.queue)
    }

    /// 下から `k` 番目の乾燥レイヤーの濃度倍率を変える
    pub fn set_layer_density(&mut self, k: usize, density: f32) {
        self.canvas.layers[k].density = density;
        self.canvas.sync_layers(&self.queue);
    }

    /// 乾燥レイヤーの枚数
    pub fn layer_count(&self) -> usize {
        self.canvas.layers.len()
    }

    /// 全テクスチャの読み戻し(作品保存と同じ中身)
    pub fn export_state(&self) -> Result<WorkTextures, String> {
        self.canvas.export_state(&self.device, &self.queue)
    }

    /// 作品ファイル(works/*.kasane と同じ形式)のバイト列へ書き出す。アプリの作品保存と同じ中身
    pub fn encode_work(&self) -> Result<Vec<u8>, String> {
        let file = work::WorkFile {
            canvas: self.canvas.spec(),
            params: self.params,
            palette: self.palette.clone(),
            layers: self
                .canvas
                .layers
                .iter()
                .map(|l| work::StoredLayer {
                    slot: l.slot,
                    visible: l.visible,
                    density: l.density,
                })
                .collect(),
            layer_palettes: self.canvas.layer_palettes.clone(),
            textures: self.export_state()?,
        };
        work::encode(&file)
    }

    /// 作品ファイルのバイト列を読み込んで状態を差し替える(アプリの作品読込と同じ復元)。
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
        self.canvas.import_state(&self.queue, &file.textures)?;
        self.canvas.layers = file
            .layers
            .iter()
            .map(|l| DriedLayer {
                slot: l.slot,
                visible: l.visible,
                density: l.density,
            })
            .collect();
        self.canvas.layer_palettes = file.layer_palettes;
        self.canvas.sync_layers(&self.queue);
        self.set_palette(file.palette);
        self.params = file.params;
        Ok(())
    }

    /// display と同じシェーダーでキャンバス全体をオフスクリーンに1回描く(読み戻しなし)。
    /// 表示コストの計測用。完了を待つなら [`Self::wait_idle`]
    pub fn render_display(&self) -> Result<(), String> {
        self.canvas.render_offscreen(&self.device, &self.queue)
    }

    /// 乾燥レイヤーの合成キャッシュを1回焼く(読み戻しなし)。焼き直しコストの計測用。
    /// 完了を待つなら [`Self::wait_idle`]
    pub fn render_dried_cache(&self) -> Result<(), String> {
        self.canvas.render_dried_cache(&self.device, &self.queue)
    }

    /// ping-pong の2枚が食い違っているテクセル数([水, 浮遊, 沈着])
    pub fn pingpong_mismatch(&self) -> Result<[usize; 3], String> {
        self.canvas.pingpong_mismatch(&self.device, &self.queue)
    }

    /// 投入済みの GPU 処理が全部終わるまで待つ(計測の区切り)
    pub fn wait_idle(&self) {
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
    }

    /// 湿レイヤーの [水, 浮遊, 沈着] を読み戻す(混色皿の保存と同じ経路)
    pub fn export_wet(&self) -> Result<[Vec<f32>; 3], String> {
        self.canvas.export_wet(&self.device, &self.queue)
    }

    /// 湿レイヤーの [水, 浮遊, 沈着] を書き戻す(混色皿の復元と同じ経路)
    pub fn import_wet(&mut self, wet: &[Vec<f32>; 3]) -> Result<(), String> {
        self.canvas.import_wet(&self.queue, wet)
    }

    /// アプリの PNG 書き出しと同じ画像(レンダ格子の解像度、全体・無回転)を読み戻す
    pub fn export_image(&self) -> Result<Image, String> {
        let rgba = self
            .canvas
            .export_image(&self.device, &self.queue, &ViewUniform::default())?;
        let spec = self.canvas.spec();
        Ok(Image {
            width: spec.render_width,
            height: spec.render_height,
            rgba,
        })
    }

    /// 現在の見た目をシミュ格子の解像度で読み戻す
    pub fn snapshot(&self) -> Result<Image, String> {
        // ビュー変換なし(キャンバス全体・無回転)で焼く
        let rgba = self
            .canvas
            .snapshot(&self.device, &self.queue, &ViewUniform::default())?;
        let spec = self.canvas.spec();
        Ok(Image {
            width: spec.width,
            height: spec.height,
            rgba,
        })
    }
}

/// frame() は submit するだけで完了を待たないので、読み戻しで終わらない使い方では
/// 未完了の処理が積み残る。wgpu は Queue の破棄時に完了を最大 6.3 秒しか待たず、
/// 超えると panic するため、破棄の前に待ち切る
impl Drop for HeadlessCanvas {
    fn drop(&mut self) {
        self.wait_idle();
    }
}

/// キャンバスの見た目(sRGB の RGBA8、行連続、width × height)
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// 画素 (x, y) の RGB(0..1、sRGB のまま)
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

    /// PNG として書き出す(テスト失敗時に目で確かめる用)
    pub fn save_png(&self, path: &Path) -> Result<(), String> {
        self.save_png_at(path, None)
    }

    /// PNG として書き出し、`pixels_per_meter` があれば印刷の解像度(pHYs)も書く(アプリの書き出しと同じ形)
    pub fn save_png_at(&self, path: &Path, pixels_per_meter: Option<u32>) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("{} を作れません: {e}", dir.display()))?;
        }
        crate::export::save_png(path, self.width, self.height, &self.rgba, pixels_per_meter)
    }
}
