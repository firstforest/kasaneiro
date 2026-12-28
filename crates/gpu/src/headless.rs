//! 各操作はアプリの同名操作と同じ経路を通る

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

pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

pub const LINE_FRAME_SPLATS: usize = 32;

pub struct HeadlessCanvas {
    canvas: GpuCanvas,
    palette: Palette,
    pub params: SimParams,
    /// headless は1フレーム=1刻み(1/60 秒)
    pub steps_per_frame: u32,
    brush_clock: BrushClock,
}

impl HeadlessCanvas {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        shader_dir: PathBuf,
        spec: CanvasSpec,
    ) -> Result<Self, String> {
        Self::with_format(device, queue, shader_dir, spec, TARGET_FORMAT)
    }

    /// スナップショットの見た目(sRGB かどうか)が表示先フォーマットで決まる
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
        let palette = Palette::default_palette();
        canvas.set_palette(&palette);
        Ok(Self {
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
        self.canvas.set_palette(&palette);
        self.palette = palette;
    }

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

    pub fn start_journal(&mut self) -> Result<(), String> {
        let brush = self.brush_load()?;
        self.canvas.start_journal(&self.palette, brush, false);
        Ok(())
    }

    pub fn journal_bytes(&self) -> Option<Vec<u8>> {
        self.canvas.journal_bytes()
    }

    pub(crate) fn raw_frame(&mut self, frame: &Frame) {
        self.canvas.step(frame);
        self.canvas.poll_brush();
    }

    pub(crate) fn gpu(&mut self) -> &mut GpuCanvas {
        &mut self.canvas
    }

    /// ペンは描き始めに下地を複製する。シミュは進めない(sim_steps = 0)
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

    pub fn transform_line(
        &mut self,
        target: LineLayer,
        transform: &LineTransform,
    ) -> Result<(), String> {
        self.canvas.transform_line(target, transform)
    }

    /// 元の絵を1回だけ複製し、行き先が変わるたびに複製から作り直す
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

    pub fn cancel_line_transform(&mut self, target: LineLayer) {
        self.canvas.restore_line_base(target);
    }

    pub fn set_line_full_dispatch(&mut self, on: bool) {
        self.canvas.line_full_dispatch = on;
    }

    pub fn read_line(&self, target: LineLayer) -> Result<Vec<f32>, String> {
        self.canvas.read_line(target)
    }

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

    pub fn merge_into_base(&mut self, count: usize) -> Result<(), String> {
        self.canvas.merge_into_base(count)
    }

    pub fn fast_dry(&mut self) -> Result<(), String> {
        self.canvas.fast_dry()
    }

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

    pub fn render_display(&self) -> Result<(), String> {
        self.canvas.render_offscreen()
    }

    pub fn render_dried_cache(&self) -> Result<(), String> {
        self.canvas.render_dried_cache()
    }

    pub fn pingpong_mismatch(&self) -> Result<[usize; 3], String> {
        self.canvas.pingpong_mismatch()
    }

    pub fn wait_idle(&self) {
        self.canvas.wait_idle();
    }

    pub fn export_wet(&self) -> Result<[Vec<f32>; 3], String> {
        self.canvas.export_wet()
    }

    pub fn import_wet(&mut self, wet: &[Vec<f32>; 3]) -> Result<(), String> {
        self.canvas.import_wet(wet)
    }

    pub fn export_image(&self) -> Result<Image, String> {
        let rgba = self.canvas.export_image(&ViewUniform::default())?;
        let spec = self.canvas.spec();
        Ok(Image {
            width: spec.render_width,
            height: spec.render_height,
            rgba,
        })
    }

    pub fn display_image(
        &self,
        view: &ViewUniform,
        width: u32,
        height: u32,
    ) -> Result<Image, String> {
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let rgba = self.canvas.begin_display_image(view, extent)?.wait()?;
        Ok(Image {
            width,
            height,
            rgba,
        })
    }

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

/// wgpu は Queue の破棄時に完了を最大 6.3 秒しか待たず、超えると panic するため、破棄の前に待ち切る
impl Drop for HeadlessCanvas {
    fn drop(&mut self) {
        self.wait_idle();
    }
}

#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn rgb(&self, x: u32, y: u32) -> [f32; 3] {
        let i = ((y * self.width + x) * 4) as usize;
        [0, 1, 2].map(|c| self.rgba[i + c] as f32 / 255.0)
    }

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
