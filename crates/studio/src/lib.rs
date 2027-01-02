mod brush_load;
mod cues;
mod drying;
mod eyedropper;
mod files;
pub mod filming;
mod flood;
mod layer_stack;
mod selection;
mod stroke;
mod undo;
mod water;

pub use files::WorkCopy;

use ::brush::load::BrushLoad;
use ::tool::{ActiveLayer, ToolState};
use canvas::{CanvasSpec, DEFAULT_CANVAS};
use cue::DryAction;
use cues::CueOut;
use document::Document;
use gpu::hot_reload::ShaderWatcher;
use gpu::{Frame, GpuCanvas, MIX_CANVAS, wgpu};
use history::History;
use lasso::Lasso;
use lineart::Selection;
use params::SimParams;
use pigment::{Palette, Pigment};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use usage::{Refusal, Undone};
use water::WaterWatch;

pub type SharedCanvas = Arc<RwLock<GpuCanvas>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Canvas,
    MixPad,
}

pub struct GpuHandles {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub target_format: wgpu::TextureFormat,
    pub shader_dir: PathBuf,
}

pub struct Settings {
    pub palette: Palette,
    pub brush_refill: BrushLoad,
    pub auto_refill: bool,
    pub send_cues: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            palette: Palette::default_palette(),
            brush_refill: BrushLoad::default(),
            auto_refill: false,
            send_cues: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Status(String),
    Refused(Refusal),
    Undone(Undone),
    Dried(DryAction),
}

pub struct Studio {
    gpu: GpuHandles,
    canvas: SharedCanvas,
    mixpad: SharedCanvas,
    spec: CanvasSpec,
    shader_watcher: ShaderWatcher,
    shader_error: Option<String>,
    params: SimParams,
    tools: ToolState,
    palette: Palette,
    history: History,
    document: Document,
    selection: Option<Selection>,
    lasso: Option<Lasso>,
    cues: CueOut,
    painting: bool,
    brush: BrushLoad,
    brush_refill: BrushLoad,
    auto_refill: bool,
    mixpad_changed_brush: bool,
    events: Vec<Event>,
    water: WaterWatch,
}

impl Studio {
    pub fn new(gpu: GpuHandles, settings: Settings) -> Self {
        let Settings {
            palette,
            brush_refill,
            auto_refill,
            send_cues,
        } = settings;
        let mut canvas = gpu.canvas(DEFAULT_CANVAS, None, true);
        let shader_error = canvas.rebuild_pipelines().err();
        if let Some(e) = &shader_error {
            log::error!("WGSL の初回ビルドに失敗: {e}");
        }
        canvas.set_palette(&palette);
        canvas.set_brush(brush_refill);
        canvas.start_journal(&palette, brush_refill, false);
        let mut mixpad = gpu.canvas(MIX_CANVAS, Some(canvas.brush_buffer()), false);
        mixpad.reuse_pipelines_from(&canvas);
        mixpad.set_palette(&palette);
        Self {
            shader_watcher: ShaderWatcher::new(&gpu.shader_dir),
            gpu,
            canvas: Arc::new(RwLock::new(canvas)),
            mixpad: Arc::new(RwLock::new(mixpad)),
            spec: DEFAULT_CANVAS,
            shader_error,
            params: SimParams::default(),
            tools: ToolState::default(),
            palette,
            history: History::default(),
            document: Document::default(),
            selection: None,
            lasso: None,
            cues: CueOut::new(DEFAULT_CANVAS, send_cues),
            painting: false,
            brush: brush_refill,
            brush_refill,
            auto_refill,
            mixpad_changed_brush: false,
            events: Vec::new(),
            water: WaterWatch::default(),
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    pub fn surface(&self, surface: Surface) -> &SharedCanvas {
        match surface {
            Surface::Canvas => &self.canvas,
            Surface::MixPad => &self.mixpad,
        }
    }

    pub fn canvas_spec(&self) -> CanvasSpec {
        self.spec
    }

    pub fn params(&self) -> &SimParams {
        &self.params
    }

    pub fn params_mut(&mut self) -> &mut SimParams {
        &mut self.params
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub fn is_painting(&self) -> bool {
        self.painting
    }

    pub fn has_picture(&self) -> bool {
        self.document.is_painted() || !self.canvas.read().unwrap().layers().is_empty()
    }

    pub fn shader_error(&self) -> Option<&str> {
        self.shader_error.as_deref()
    }

    pub fn reload_changed_shaders(&mut self) {
        if !self.shader_watcher.take_dirty() {
            return;
        }
        let mut canvas = self.canvas.write().unwrap();
        self.shader_error = canvas.rebuild_pipelines().err();
        self.mixpad.write().unwrap().reuse_pipelines_from(&canvas);
    }

    /// 筆の中身を共有しているので、混色皿 → 本体の順に進める
    pub fn step(&mut self, canvas_frame: Option<&Frame>, mixpad_frame: Option<&Frame>) {
        let mixpad_used_brush =
            mixpad_frame.is_some_and(|frame| self.mixpad.write().unwrap().step(frame));
        let mut canvas = self.canvas.write().unwrap();
        if mixpad_used_brush {
            self.mixpad_changed_brush = true;
            canvas.brush_touched_elsewhere();
        }
        if let Some(frame) = canvas_frame {
            canvas.step(frame);
        }
        drop(canvas);
        let sim_steps = canvas_frame.map_or(0, |frame| frame.sim_steps);
        if self.history.wet_filled() {
            self.document.flowed(sim_steps as f32 / clock::TICK_HZ);
        }
        self.watch_water(sim_steps);
    }

    pub fn tools(&self) -> &ToolState {
        &self.tools
    }

    pub fn edit_tools(&mut self, edit: impl FnOnce(&mut ToolState)) {
        if self.painting {
            self.tools.edit_unless_destination_changes(edit);
        } else {
            edit(&mut self.tools);
        }
        self.apply_tools();
    }

    pub fn apply_tools(&mut self) {
        self.tools.write_params(&mut self.params);
        self.confirm_selection_left_behind();
        self.drop_lasso_left_behind();
    }

    pub fn select_layer(&mut self, layer: ActiveLayer) -> bool {
        if self.painting {
            return false;
        }
        self.edit_tools(|t| t.select_layer(layer));
        true
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.apply_palette();
    }

    pub fn set_pigment(&mut self, slot: usize, pigment: Pigment) {
        self.palette.pigments[slot] = pigment;
        self.apply_palette();
    }

    pub fn rename_pigment(&mut self, slot: usize, name: String) {
        self.palette.pigments[slot].name = name;
    }

    fn apply_palette(&mut self) {
        self.canvas.write().unwrap().set_palette(&self.palette);
        self.mixpad.write().unwrap().set_palette(&self.palette);
    }

    pub fn clear(&mut self) {
        self.stop_fast_forward();
        self.canvas.write().unwrap().clear();
        self.history.clear();
        self.selection = None;
        self.lasso = None;
        self.leave_missing_layer();
        self.document.reset();
    }

    pub fn clear_mixpad(&mut self) {
        self.mixpad.write().unwrap().clear();
    }

    pub fn recreate_canvas(&mut self, spec: CanvasSpec) {
        self.stop_fast_forward();
        self.sync_brush();
        {
            let mut current = self.canvas.write().unwrap();
            let mut fresh = self.gpu.canvas(spec, Some(current.brush_buffer()), true);
            fresh.reuse_pipelines_from(&current);
            fresh.set_palette(&self.palette);
            fresh.set_brush(self.brush);
            *current = fresh;
        }
        self.spec = spec;
        self.cues.set_canvas(spec);
        self.history.clear();
        self.selection = None;
        self.lasso = None;
        self.painting = false;
        self.leave_missing_layer();
        self.document.reset();
    }

    fn unless_painting(&mut self, operation: impl FnOnce(&mut Self)) {
        if !self.painting {
            operation(self);
        }
    }

    fn change_picture(
        &mut self,
        action: impl FnOnce(&mut GpuCanvas) -> Result<(), String>,
    ) -> bool {
        let result = action(&mut self.canvas.write().unwrap());
        match result {
            Ok(()) => {
                self.document.picture_changed();
                true
            }
            Err(e) => {
                self.report_failure(e);
                false
            }
        }
    }

    fn report_status(&mut self, text: impl Into<String>) {
        self.events.push(Event::Status(text.into()));
    }

    fn report_refusal(&mut self, why: Refusal) {
        self.events.push(Event::Refused(why));
    }

    fn report_failure(&mut self, error: String) {
        self.report_refusal(Refusal::Failed);
        self.report_status(error);
    }
}

impl GpuHandles {
    fn canvas(
        &self,
        spec: CanvasSpec,
        shared_brush: Option<wgpu::Buffer>,
        reads_back_brush: bool,
    ) -> GpuCanvas {
        GpuCanvas::with_brush(
            self.device.clone(),
            self.queue.clone(),
            self.target_format,
            self.shader_dir.clone(),
            spec,
            shared_brush,
            reads_back_brush,
        )
    }
}
