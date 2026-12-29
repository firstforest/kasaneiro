pub mod headless;
pub mod hot_reload;
pub mod journal_replay;
pub mod prelude;

mod brush;
mod frame;
mod init;
mod persist;
mod readback;
mod shader_error;
mod snapshot;
mod water_peak;

pub use frame::Frame;
use gpu_wire::FloodHeader;
use gpu_wire::LayerUniform;
pub use gpu_wire::{BASE_SLICES, ViewUniform};
use layers::{DriedLayer, LayerStack, MAX_LAYERS, SlotMoves};
use prelude::MIX_DATA_VEC4S;
pub use readback::Readback;
pub use wgpu;
pub use work::WorkTextures;

/// 右パネルの幅に 1 テクセル ≒ 1 画面 px で収まる大きさ
pub const MIX_CANVAS_SIZE: u32 = 256;

pub const MIX_CANVAS: CanvasSpec = CanvasSpec::square(MIX_CANVAS_SIZE);

/// 塊ごとに足跡の範囲だけ回すので、小さいほど範囲が狭く、大きいほど dispatch が減る
const LINE_REDRAW_CHUNK: usize = 256;

const _: () = assert!(LINE_REDRAW_CHUNK <= MAX_SPLATS);
use gpu_wire::PALETTE_SLOTS;
use lineart::LineLayer;
use prelude::{LIVE_PALETTE, shader_prelude, tile_counts};

use ::brush::Splat;
use canvas::CanvasSpec;
use gpu_wire::LineDispatch;
pub use gpu_wire::MAX_SPLATS;
use gpu_wire::SplatHeader;
use journal::{Journal, JournalHeader, Op};
use lineart::LineTransform;
use params::SimParams;
use shader_error::{ShaderSource, describe_error};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const SIM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// 値は 0..1 の反射率・透過率なので半精度で足りる
const DRIED_CACHE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const TEX_KINDS: usize = 3;

const PAPER_SEED: u32 = 0x5EED;

/// スライダー範囲より広めの安全弁
const MAX_RELAX_ITERS: u32 = 64;

/// スライダー範囲より広めの安全弁
const MAX_DIFFUSE_ITERS: u32 = 32;

#[derive(Clone, Copy)]
enum ComputeLayout {
    Common,
    Bake,
    Raster,
    TileScan,
    TileDilate,
    WaterPeak,
}

/// パスが dst へ書くテクスチャの集合。ビット = [水, 浮遊, 沈着] の順
type WetWrites = usize;
const WRITES_NONE: WetWrites = 0;
const WRITES_WATER: WetWrites = 1 << 0;
const WRITES_SUSP: WetWrites = 1 << 1;
const WRITES_DEP: WetWrites = 1 << 2;
const WRITES_ALL: WetWrites = WRITES_WATER | WRITES_SUSP | WRITES_DEP;
const PARITIES: usize = 1 << TEX_KINDS;

/// 書くテクスチャはシェーダーの `textureStore` と揃える(ずれると古い面が最新扱いになる)。
/// COPY のタイルが揃うのは、シミュが進むフレームに必ず3枚とも書くパス(splat か transfer)が入るため
const COMPUTE_SHADERS: &[(&str, ComputeLayout, WetWrites)] = &[
    ("splat.wgsl", ComputeLayout::Common, WRITES_ALL),
    ("brush.wgsl", ComputeLayout::Common, WRITES_NONE),
    ("velocity.wgsl", ComputeLayout::Common, WRITES_WATER),
    ("relax.wgsl", ComputeLayout::Common, WRITES_WATER),
    ("flowout.wgsl", ComputeLayout::Common, WRITES_WATER),
    (
        "advect.wgsl",
        ComputeLayout::Common,
        WRITES_WATER | WRITES_SUSP,
    ),
    (
        "diffuse.wgsl",
        ComputeLayout::Common,
        WRITES_WATER | WRITES_SUSP,
    ),
    ("transfer.wgsl", ComputeLayout::Common, WRITES_ALL),
    ("bake.wgsl", ComputeLayout::Bake, WRITES_ALL),
    ("fastdry.wgsl", ComputeLayout::Common, WRITES_ALL),
    ("rewet.wgsl", ComputeLayout::Common, WRITES_ALL),
    ("flood.wgsl", ComputeLayout::Common, WRITES_ALL),
    ("linesplat.wgsl", ComputeLayout::Raster, WRITES_NONE),
    ("linexform.wgsl", ComputeLayout::Raster, WRITES_NONE),
    ("tilescan.wgsl", ComputeLayout::TileScan, WRITES_NONE),
    ("tiledilate.wgsl", ComputeLayout::TileDilate, WRITES_NONE),
    ("waterpeak.wgsl", ComputeLayout::WaterPeak, WRITES_NONE),
];

fn wet_writes(name: &str) -> WetWrites {
    COMPUTE_SHADERS
        .iter()
        .find(|(n, ..)| *n == name)
        .map(|&(_, _, writes)| writes)
        .unwrap_or_else(|| panic!("compute シェーダー {name} が未登録です(COMPUTE_SHADERS を確認)"))
}

#[derive(Clone)]
struct Pipelines {
    compute: HashMap<&'static str, wgpu::ComputePipeline>,
    display: wgpu::RenderPipeline,
    snapshot: wgpu::RenderPipeline,
    dried_cache: wgpu::ComputePipeline,
}

impl Pipelines {
    fn compute(&self, name: &str) -> &wgpu::ComputePipeline {
        self.compute.get(name).unwrap_or_else(|| {
            panic!("compute パイプライン {name} が未登録です(COMPUTE_SHADERS を確認)")
        })
    }
}

/// Web 版はファイルを読めないので常に埋め込む
#[cfg(any(feature = "embed-assets", target_arch = "wasm32"))]
static EMBEDDED_SHADERS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/shaders");

#[cfg(not(target_arch = "wasm32"))]
fn recv_mapped<T>(rx: &std::sync::mpsc::Receiver<T>) -> Result<T, String> {
    rx.recv()
        .map_err(|e| format!("map コールバックが届きません: {e}"))
}

/// ブラウザでは map_async のコールバックがイベントループに戻るまで届かず、待つとタブが固まる
#[cfg(target_arch = "wasm32")]
fn recv_mapped<T>(rx: &std::sync::mpsc::Receiver<T>) -> Result<T, String> {
    rx.try_recv()
        .map_err(|_| "Web 版では GPU の読み戻しを待てないため、この操作は使えません".to_owned())
}

pub struct GpuCanvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    // embed-assets では実行時ロードしないため未読になる
    #[cfg_attr(
        any(feature = "embed-assets", target_arch = "wasm32"),
        allow(dead_code)
    )]
    shader_dir: PathBuf,
    target_format: wgpu::TextureFormat,
    spec: CanvasSpec,
    /// common.wgsl の tile_counts と一致する
    tiles: [u32; 2],
    textures: [[wgpu::Texture; 2]; TEX_KINDS],
    sim_views: [[wgpu::TextureView; 2]; TEX_KINDS],
    wet_backup: [wgpu::Texture; TEX_KINDS],
    paper_view: wgpu::TextureView,
    /// 添字 = `current`
    compute_bind_groups: [wgpu::BindGroup; PARITIES],
    /// 添字 = `current`
    display_bind_groups: [wgpu::BindGroup; PARITIES],
    params_buffer: wgpu::Buffer,
    splat_buffer: wgpu::Buffer,
    splat_chunks: wgpu::Buffer,
    mix_buffer: wgpu::Buffer,
    physics_buffer: wgpu::Buffer,
    view_buffer: wgpu::Buffer,
    live_mix: [[f32; 4]; mix::PIGMENT_VEC4S],
    compute_layout: wgpu::PipelineLayout,
    display_layout: wgpu::PipelineLayout,
    dried_cache_bind_group: wgpu::BindGroup,
    dried_cache_layout: wgpu::PipelineLayout,
    /// sync_layers が &self なので atomic にしている
    dried_cache_dirty: AtomicBool,
    /// SimParams のうちキャッシュに効く (pigment_density, compose_mode, edge_aa) のビット列
    dried_cache_key: Option<(u32, u32, u32)>,
    /// スライス = レイヤースロット、rgba = 4顔料濃度
    dried_texture: wgpu::Texture,
    dried_slice_views: Vec<wgpu::TextureView>,
    dried_cache_texture: wgpu::Texture,
    /// 0 = 乗算 / 1 = KM
    base_texture: wgpu::Texture,
    layers_buffer: wgpu::Buffer,
    bake_bgl: wgpu::BindGroupLayout,
    bake_layout: wgpu::PipelineLayout,
    /// LineLayer::index の順。レンダ格子
    line_textures: [wgpu::Texture; 3],
    /// 描き始めのペン層か、変形を始めたときの対象の層。ストロークと変形は同時に進まないので1枚で足りる
    pen_base: wgpu::Texture,
    pub(crate) line_full_dispatch: bool,
    /// LineLayer::index の順
    raster_bind_groups: [wgpu::BindGroup; 3],
    raster_layout: wgpu::PipelineLayout,
    /// 水・浮遊顔料の最新の面を読むので `current` で引く
    tilescan_bind_groups: [wgpu::BindGroup; PARITIES],
    tiledilate_bind_group: wgpu::BindGroup,
    /// 2枚を揃えずに書き替える操作の後は [`GpuCanvas::mark_tiles_dirty`] を呼ぶ(0 のタイルは各パスが書き込みごと省く)
    tile_dirty_buffer: wgpu::Buffer,
    num_tiles: u32,
    tilescan_layout: wgpu::PipelineLayout,
    tiledilate_layout: wgpu::PipelineLayout,
    water_peak_bgl: wgpu::BindGroupLayout,
    water_peak_layout: wgpu::PipelineLayout,
    layers: LayerStack,
    /// 正典は GPU。CPU は読み戻した値を表示と操作の起点に使う
    brush: brush::GpuBrush,
    /// シェーダーが一度も通っていない/壊れている間は None(描画をスキップして継続)
    pipelines: Option<Pipelines>,
    /// 湿レイヤー3枚それぞれの最新の面([`WetWrites`] と同じビット)
    current: usize,
    snapshot_format: wgpu::TextureFormat,
    snapshot_texture: wgpu::Texture,
    snapshot_view: wgpu::TextureView,
    snapshot_buffer: wgpu::Buffer,
    clear_texture: bool,
    /// Some の間、このキャンバスの絵を変える命令をすべて足す。&self の操作からも足すので Mutex にしている
    journal: Mutex<Option<Journal>>,
    /// フレームの外の操作はこの値で走るので、記録の起点に残す
    params_written: Mutex<SimParams>,
}

impl GpuCanvas {
    fn rec(&self, record: impl FnOnce(&mut Journal)) {
        if let Some(journal) = self.journal.lock().unwrap().as_mut() {
            record(journal);
        }
    }

    pub(crate) fn write_params(&self, params: &SimParams) {
        self.queue
            .write_buffer(&self.params_buffer, 0, bytemuck::bytes_of(params));
        *self.params_written.lock().unwrap() = *params;
    }

    pub fn start_journal(
        &mut self,
        palette: &pigment::Palette,
        brush: ::brush::load::BrushLoad,
        base: bool,
    ) {
        let header = JournalHeader {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            canvas: self.spec,
            palette: palette.clone(),
            brush,
            params: *self.params_written.lock().unwrap(),
            base,
        };
        *self.journal.lock().unwrap() = Some(Journal::new(&header));
    }

    pub fn set_journal(&mut self, journal: Option<Journal>) {
        *self.journal.lock().unwrap() = journal;
    }

    pub fn journal_bytes(&self) -> Option<Vec<u8>> {
        self.journal.lock().unwrap().as_ref().map(Journal::to_bytes)
    }

    pub fn journal_steps(&self) -> Option<u64> {
        self.journal.lock().unwrap().as_ref().map(Journal::steps)
    }

    pub fn spec(&self) -> CanvasSpec {
        self.spec
    }

    fn extent(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.spec.width,
            height: self.spec.height,
            depth_or_array_layers: 1,
        }
    }

    fn render_extent(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.spec.render_width,
            height: self.spec.render_height,
            depth_or_array_layers: 1,
        }
    }

    pub(crate) fn sim_workgroups(&self) -> [u32; 2] {
        [self.spec.width.div_ceil(8), self.spec.height.div_ceil(8)]
    }

    pub(crate) fn line_dispatch(
        &self,
        params: &SimParams,
        splats: &[Splat],
    ) -> Option<LineDispatch> {
        if self.line_full_dispatch {
            Some(LineDispatch::full(&self.spec))
        } else {
            LineDispatch::covering(&self.spec, params, splats)
        }
    }

    /// スロットは焼き込み時に上書きされるため、乾燥レイヤーのテクスチャ自体はクリア不要
    pub fn clear(&mut self) {
        self.rec(|j| j.op(&Op::Clear));
        let textures: Vec<&wgpu::Texture> = self
            .textures
            .iter()
            .flatten()
            .chain(self.line_textures.iter())
            .collect();
        self.zero_textures(&textures);
        self.mark_tiles_dirty();
        self.layers.clear();
        self.sync_layers_quiet();
    }

    pub fn clear_wet(&self) {
        self.rec(|j| j.op(&Op::ClearWet));
        let textures: Vec<&wgpu::Texture> = self.textures.iter().flatten().collect();
        self.zero_textures(&textures);
        self.mark_tiles_dirty();
    }

    /// `CLEAR_TEXTURE` が使えないデバイスではゼロ埋めのバイト列を書く
    fn zero_textures(&self, textures: &[&wgpu::Texture]) {
        if self.clear_texture {
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("clear_textures"),
                });
            for texture in textures {
                encoder.clear_texture(texture, &wgpu::ImageSubresourceRange::default());
            }
            self.queue.submit([encoder.finish()]);
            return;
        }
        let max_bytes = textures
            .iter()
            .map(|t| t.width() * t.height() * t.format().block_copy_size(None).unwrap_or(0))
            .max()
            .unwrap_or(0);
        let zeros = vec![0u8; max_bytes as usize];
        for texture in textures {
            let texel = texture.format().block_copy_size(None).unwrap_or(0);
            let (width, height) = (texture.width(), texture.height());
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &zeros[..(width * height * texel) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * texel),
                    rows_per_image: None,
                },
                texture.size(),
            );
        }
    }

    pub fn layers(&self) -> &LayerStack {
        &self.layers
    }

    pub fn set_layer_visible(&mut self, index: usize, visible: bool) {
        self.layers.set_visible(index, visible);
        self.sync_layers();
    }

    pub fn set_layer_density(&mut self, index: usize, density: f32) {
        self.layers.set_density(index, density);
        self.sync_layers();
    }

    pub fn swap_layers(&mut self, a: usize, b: usize) {
        self.layers.swap(a, b);
        self.sync_layers();
    }

    /// この後のフレームで splat + シミュが current を書き替える前に呼ぶ
    pub fn backup_wet(&self) {
        self.rec(|j| j.op(&Op::BackupWet));
        self.copy_wet("wet_backup", true);
    }

    /// current に書くので、次フレームの表示・シミュがここから続く
    pub fn restore_wet(&self) {
        self.rec(|j| j.op(&Op::RestoreWet));
        self.copy_wet("wet_restore", false);
        self.mark_tiles_dirty();
    }

    fn live_side(&self, kind: usize) -> usize {
        (self.current >> kind) & 1
    }

    fn live_texture(&self, kind: usize) -> &wgpu::Texture {
        &self.textures[kind][self.live_side(kind)]
    }

    fn copy_wet(&self, label: &str, backup: bool) {
        let extent = self.extent();
        fn at(texture: &wgpu::Texture) -> wgpu::TexelCopyTextureInfo<'_> {
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            }
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        for kind in 0..TEX_KINDS {
            let live = self.live_texture(kind);
            let saved = &self.wet_backup[kind];
            let (src, dst) = if backup { (live, saved) } else { (saved, live) };
            encoder.copy_texture_to_texture(at(src), at(dst), extent);
        }
        self.queue.submit([encoder.finish()]);
    }

    pub(crate) fn raster_bind_group(&self, target: LineLayer) -> &wgpu::BindGroup {
        &self.raster_bind_groups[target.index()]
    }

    pub fn clear_line(&self, target: LineLayer) {
        self.rec(|j| j.op(&Op::ClearLine(target.index() as u8)));
        self.zero_textures(&[&self.line_textures[target.index()]]);
    }

    pub fn snapshot_pen_base(&self) {
        self.snapshot_line_base(LineLayer::Pen);
    }

    pub fn snapshot_line_base(&self, target: LineLayer) {
        self.rec(|j| j.op(&Op::SnapshotLineBase(target.index() as u8)));
        self.snapshot_line_base_quiet(target);
    }

    /// 記録には足さない(別の操作の内側から呼ぶ)
    fn snapshot_line_base_quiet(&self, target: LineLayer) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("snapshot_line_base"),
            });
        self.copy_line(
            &mut encoder,
            &self.line_textures[target.index()],
            &self.pen_base,
        );
        self.queue.submit([encoder.finish()]);
    }

    pub fn restore_line_base(&self, target: LineLayer) {
        self.rec(|j| j.op(&Op::RestoreLineBase(target.index() as u8)));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("restore_line_base"),
            });
        self.copy_line(
            &mut encoder,
            &self.pen_base,
            &self.line_textures[target.index()],
        );
        self.queue.submit([encoder.finish()]);
    }

    fn copy_line(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        from: &wgpu::Texture,
        to: &wgpu::Texture,
    ) {
        fn at(texture: &wgpu::Texture) -> wgpu::TexelCopyTextureInfo<'_> {
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            }
        }
        encoder.copy_texture_to_texture(at(from), at(to), self.render_extent());
    }

    /// フレーム外の即時実行(splat バッファの先頭は次の線画・流体のパスが上書きする)
    pub fn apply_line_transform(
        &self,
        target: LineLayer,
        transform: &LineTransform,
    ) -> Result<(), String> {
        self.apply_line_transform_quiet(target, transform)?;
        self.rec(|j| j.op(&Op::ApplyLineTransform(target.index() as u8, *transform)));
        Ok(())
    }

    /// 記録には足さない
    fn apply_line_transform_quiet(
        &self,
        target: LineLayer,
        transform: &LineTransform,
    ) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("line_transform_encoder"),
            });
        self.copy_line(
            &mut encoder,
            &self.pen_base,
            &self.line_textures[target.index()],
        );
        if let Some((header, range)) = gpu_wire::transform_dispatch(transform, &self.spec) {
            self.queue
                .write_buffer(&self.splat_buffer, 0, bytemuck::bytes_of(&header));
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("line_transform_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipelines.compute("linexform.wgsl"));
            pass.set_bind_group(0, &self.raster_bind_groups[target.index()], &[]);
            pass.dispatch_workgroups(range.groups[0], range.groups[1], 1);
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    pub fn transform_line(
        &self,
        target: LineLayer,
        transform: &LineTransform,
    ) -> Result<(), String> {
        self.snapshot_line_base_quiet(target);
        self.apply_line_transform_quiet(target, transform)?;
        self.rec(|j| j.op(&Op::TransformLine(target.index() as u8, *transform)));
        Ok(())
    }

    pub fn redraw_stroke(
        &self,
        target: LineLayer,
        segments: &[lineart::LineSegment],
    ) -> Result<(), String> {
        for (i, (params, splats)) in segments.iter().enumerate() {
            if i == 0 {
                self.rasterize_line(target, params, splats)?;
            } else {
                self.continue_line(target, params, splats)?;
            }
        }
        Ok(())
    }

    /// 保存済みの実効パラメータで回すので、現在のスライダー値に依らず過去の線の形が保たれる。
    /// フレーム外の即時実行(params_buffer は次フレームの encode_frame が上書きする)
    pub fn rasterize_line(
        &self,
        target: LineLayer,
        params: &SimParams,
        splats: &[Splat],
    ) -> Result<(), String> {
        self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        self.rec(|j| j.rasterize_line(target, params, splats));
        if target == LineLayer::Pen {
            self.snapshot_line_base_quiet(LineLayer::Pen);
        }
        self.rasterize_line_quiet(target, params, splats)
    }

    /// ペンの下地は描き始めのまま使う
    pub fn continue_line(
        &self,
        target: LineLayer,
        params: &SimParams,
        splats: &[Splat],
    ) -> Result<(), String> {
        self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        self.rec(|j| j.continue_line(target, params, splats));
        self.rasterize_line_quiet(target, params, splats)
    }

    fn rasterize_line_quiet(
        &self,
        target: LineLayer,
        params: &SimParams,
        splats: &[Splat],
    ) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        self.write_params(params);
        let mut bytes = Vec::new();
        let mut segments = Vec::new();
        let chunk_len = if self.line_full_dispatch {
            MAX_SPLATS
        } else {
            LINE_REDRAW_CHUNK
        };
        for chunk in splats.chunks(chunk_len) {
            let Some(range) = self.line_dispatch(params, chunk) else {
                continue;
            };
            // 線画専用の即時実行なので tilescan 向けの fluid_count は 0
            let header = SplatHeader {
                count: chunk.len() as u32,
                fluid_count: 0,
                brush_dt: 0.0,
                line_origin: range.packed_origin(),
            };
            let offset = bytes.len() as u64;
            bytes.extend_from_slice(bytemuck::bytes_of(&header));
            bytes.extend_from_slice(bytemuck::cast_slice(chunk));
            segments.push((offset, (bytes.len() as u64) - offset, range));
        }
        if segments.is_empty() {
            return Ok(());
        }
        let upload = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rasterize_line_upload"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&upload, 0, &bytes);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rasterize_line_encoder"),
            });
        for (offset, size, range) in segments {
            encoder.copy_buffer_to_buffer(&upload, offset, &self.splat_buffer, 0, size);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rasterize_line_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipelines.compute("linesplat.wgsl"));
            pass.set_bind_group(0, &self.raster_bind_groups[target.index()], &[]);
            pass.dispatch_workgroups(range.groups[0], range.groups[1], 1);
        }
        self.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// 別のキャンバスを [`GpuCanvas::with_brush`] で作るときに渡すと同じ筆を使う
    pub fn brush_buffer(&self) -> wgpu::Buffer {
        self.brush.state.clone()
    }

    /// 筆を共有する別のキャンバスの [`Self::step`] が筆の中身を変えたら、このキャンバスの `step` の前に呼ぶ
    pub fn brush_touched_elsewhere(&mut self) {
        self.brush.touched();
    }

    /// 描いている間は数フレーム遅れる
    pub fn brush_mirror(&self) -> ::brush::load::BrushLoad {
        self.brush.mirror()
    }

    pub fn set_brush(&mut self, load: ::brush::load::BrushLoad) {
        self.rec(|j| j.op(&Op::SetBrush(load)));
        self.brush.set(&self.queue, load);
    }

    /// CPU で中身を編集する前・記録に残す前に呼ぶ
    pub fn sync_brush(&mut self) -> Result<::brush::load::BrushLoad, String> {
        self.brush.sync(&self.device, &self.queue)
    }

    /// フレームのコマンドを submit した後、次の encode_frame の前に呼ぶ
    pub(crate) fn poll_brush(&mut self) {
        if let Err(e) = self.brush.poll(&self.device, false) {
            log::warn!("{e}");
        }
    }

    /// current 側だけを書き替える操作の後に呼ぶ。write_buffer なので次の submit の前に効く
    pub(crate) fn mark_tiles_dirty(&self) {
        let ones = vec![1u32; self.num_tiles as usize];
        self.queue
            .write_buffer(&self.tile_dirty_buffer, 0, bytemuck::cast_slice(&ones));
    }

    pub(crate) fn arrange_layers(&mut self, layers: Vec<DriedLayer>) -> Result<(), String> {
        self.layers.arrange(layers)?;
        self.sync_layers();
        Ok(())
    }

    fn sync_layers(&self) {
        self.rec(|j| j.op(&Op::Layers(self.layers.layers().to_vec())));
        self.sync_layers_quiet();
    }

    /// 記録には足さない(記録は呼ぶ側で済ませる)
    fn sync_layers_quiet(&self) {
        let uniform = LayerUniform::new(self.layers.layers(), self.layers.has_base(), 0);
        self.queue
            .write_buffer(&self.layers_buffer, 0, bytemuck::bytes_of(&uniform));
        self.dried_cache_dirty.store(true, Ordering::Relaxed);
    }

    /// 乗算・KM の両方式について焼くので見た目は変わらない。非表示だった層は消える
    pub fn merge_into_base(&mut self, count: usize) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut next = self.layers.clone();
        let moves = next.merge_into_base(count)?;
        self.rec(|j| j.op(&Op::MergeIntoBase(count)));
        // uniform の書き換えは次の submit の前に反映されるので、方式ごとに submit を分ける
        for (slice, force_mode) in [(0u32, 1u32), (1, 2)] {
            let uniform = LayerUniform::new(
                &self.layers.layers()[..count],
                self.layers.has_base(),
                force_mode,
            );
            self.queue
                .write_buffer(&self.layers_buffer, 0, bytemuck::bytes_of(&uniform));
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("merge_base_encoder"),
                });
            self.encode_dried_cache(&mut encoder, pipelines);
            encoder.copy_texture_to_texture(
                self.dried_cache_texture.as_image_copy(),
                wgpu::TexelCopyTextureInfo {
                    texture: &self.base_texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: slice,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                self.render_extent(),
            );
            self.queue.submit([encoder.finish()]);
        }
        self.apply_layers(next, moves);
        Ok(())
    }

    pub fn delete_dried_layer(&mut self, index: usize) -> Result<(), String> {
        let mut next = self.layers.clone();
        let moves = next.remove(index)?;
        self.rec(|j| j.op(&Op::DeleteDried(index)));
        self.apply_layers(next, moves);
        Ok(())
    }

    /// CPU の記録パレットが正典なので、GPU の混色の枠へ書き直す
    fn apply_layers(&mut self, next: LayerStack, moves: SlotMoves) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("compact_layers_encoder"),
            });
        for (from, to) in moves.0 {
            self.copy_dried_slice(&mut encoder, from, to);
        }
        self.queue.submit([encoder.finish()]);
        self.layers = next;
        for (slot, palette) in self.layers.palettes().iter().enumerate() {
            self.write_layer_mix(slot, &mix::palette_data(palette));
        }
        self.sync_layers_quiet();
    }

    fn copy_dried_slice(&self, encoder: &mut wgpu::CommandEncoder, from: usize, to: usize) {
        let at = |z: usize| wgpu::TexelCopyTextureInfo {
            texture: &self.dried_texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: z as u32,
            },
            aspect: wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(at(from), at(to), self.extent());
    }

    fn encode_dried_cache(&self, encoder: &mut wgpu::CommandEncoder, pipelines: &Pipelines) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("dried_cache_pass"),
            timestamp_writes: None,
        });
        let [wx, wy] = [
            self.spec.render_width.div_ceil(8),
            self.spec.render_height.div_ceil(8),
        ];
        pass.set_pipeline(&pipelines.dried_cache);
        pass.set_bind_group(0, &self.dried_cache_bind_group, &[]);
        pass.dispatch_workgroups(wx, wy, 1);
    }

    /// 顔料の色は live 枠だけ書き替える(乾燥済みレイヤーは記録済みスロットを参照するので色が遡らない)
    pub fn set_palette(&mut self, palette: &pigment::Palette) {
        self.rec(|j| j.op(&Op::SetPalette(palette.clone())));
        let physics = palette.physics_uniform();
        self.queue
            .write_buffer(&self.physics_buffer, 0, bytemuck::cast_slice(&physics));

        self.live_mix = mix::palette_data(palette);
        let base = mix::GLOBAL_VEC4S + LIVE_PALETTE * mix::PIGMENT_VEC4S;
        self.queue.write_buffer(
            &self.mix_buffer,
            (base * std::mem::size_of::<[f32; 4]>()) as u64,
            bytemuck::cast_slice(&self.live_mix),
        );
    }

    fn record_layer_palette(&self, slot: usize) {
        self.write_layer_mix(slot, &self.live_mix);
    }

    fn write_layer_mix(&self, slot: usize, data: &[[f32; 4]; mix::PIGMENT_VEC4S]) {
        let base = mix::GLOBAL_VEC4S + slot * mix::PIGMENT_VEC4S;
        self.queue.write_buffer(
            &self.mix_buffer,
            (base * std::mem::size_of::<[f32; 4]>()) as u64,
            bytemuck::cast_slice(data),
        );
    }

    pub fn bake_dry(&mut self, palette: &pigment::Palette) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let slot = self.layers.next_slot()?;
        self.rec(|j| j.op(&Op::BakeDry(palette.clone())));
        self.record_layer_palette(slot);

        let mut entries = Vec::new();
        for (kind, pair) in self.sim_views.iter().enumerate() {
            let src = self.live_side(kind);
            let dst = 1 - src;
            entries.push(wgpu::BindGroupEntry {
                binding: (kind * 2) as u32,
                resource: wgpu::BindingResource::TextureView(&pair[src]),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: (kind * 2 + 1) as u32,
                resource: wgpu::BindingResource::TextureView(&pair[dst]),
            });
        }
        entries.push(wgpu::BindGroupEntry {
            binding: 6,
            resource: self.params_buffer.as_entire_binding(),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 8,
            resource: wgpu::BindingResource::TextureView(&self.paper_view),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 9,
            resource: wgpu::BindingResource::TextureView(&self.dried_slice_views[slot]),
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bake_bg"),
            layout: &self.bake_bgl,
            entries: &entries,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bake_encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("bake_pass"),
                timestamp_writes: None,
            });
            let [wx, wy] = self.sim_workgroups();
            pass.set_pipeline(pipelines.compute("bake.wgsl"));
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(wx, wy, 1);
        }
        self.queue.submit([encoder.finish()]);
        self.current ^= wet_writes("bake.wgsl");
        self.mark_tiles_dirty();

        self.layers.push_dried(palette.clone())?;
        self.sync_layers_quiet();
        Ok(())
    }

    pub fn fast_dry(&mut self) -> Result<(), String> {
        self.run_oneshot("fastdry_pass", "fastdry.wgsl")?;
        self.rec(|j| j.op(&Op::FastDry));
        Ok(())
    }

    pub fn rewet(&mut self) -> Result<(), String> {
        self.run_oneshot("rewet_pass", "rewet.wgsl")?;
        self.rec(|j| j.op(&Op::Rewet));
        Ok(())
    }

    /// 囲んだ中の水を、少なくとも `water` まで増やす
    pub fn flood(&mut self, outline: &[[f32; 2]], water: f32) -> Result<(), String> {
        if outline.len() < 3 {
            return Ok(());
        }
        let header = FloodHeader {
            count: outline.len() as u32,
            water,
            _pad: [0; 2],
        };
        let mut bytes = bytemuck::bytes_of(&header).to_vec();
        bytes.extend_from_slice(bytemuck::cast_slice(outline));
        if bytes.len() as u64 > self.splat_buffer.size() {
            return Err("囲んだ線の点が多すぎます".to_owned());
        }
        self.queue.write_buffer(&self.splat_buffer, 0, &bytes);
        self.run_oneshot("flood_pass", "flood.wgsl")?;
        self.rec(|j| {
            j.op(&Op::Flood {
                outline: outline.to_vec(),
                water,
            });
        });
        Ok(())
    }

    fn run_oneshot(&mut self, label: &str, shader: &str) -> Result<(), String> {
        let pipelines = self.pipelines.as_ref().ok_or("シェーダーが未ビルドです")?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
            let [wx, wy] = self.sim_workgroups();
            pass.set_pipeline(pipelines.compute(shader));
            pass.set_bind_group(0, &self.compute_bind_groups[self.current], &[]);
            pass.dispatch_workgroups(wx, wy, 1);
        }
        self.queue.submit([encoder.finish()]);
        self.current ^= wet_writes(shader);
        self.mark_tiles_dirty();
        Ok(())
    }

    #[cfg(not(any(feature = "embed-assets", target_arch = "wasm32")))]
    fn shader_source(&self, name: &str) -> Result<String, String> {
        let path = self.shader_dir.join(name);
        std::fs::read_to_string(&path).map_err(|e| format!("{} を読めません: {e}", path.display()))
    }

    #[cfg(any(feature = "embed-assets", target_arch = "wasm32"))]
    fn shader_source(&self, name: &str) -> Result<String, String> {
        EMBEDDED_SHADERS
            .get_file(name)
            .and_then(|f| f.contents_utf8())
            .map(str::to_owned)
            .ok_or_else(|| format!("埋め込みシェーダー {name} がありません"))
    }

    pub fn reuse_pipelines_from(&mut self, other: &GpuCanvas) {
        assert_eq!(
            self.target_format, other.target_format,
            "表示先フォーマットの違うキャンバスのパイプラインは使えません"
        );
        self.pipelines.clone_from(&other.pipelines);
        self.dried_cache_dirty.store(true, Ordering::Relaxed);
    }

    #[doc(hidden)]
    pub fn debug_display_pipeline(&self) -> Option<wgpu::RenderPipeline> {
        self.pipelines.as_ref().map(|p| p.display.clone())
    }

    /// 失敗したら直前の正常なパイプラインを保持する
    pub fn rebuild_pipelines(&mut self) -> Result<(), String> {
        // 読込失敗で早期 return してもエラースコープを pop し損ねないよう、push する前に全シェーダーを読み切る
        let prelude = shader_prelude();
        let sources = COMPUTE_SHADERS
            .iter()
            .map(|&(name, ..)| name)
            .chain(["display.wgsl"])
            .map(|name| ShaderSource::concat(name, &prelude, |f| self.shader_source(f)))
            .collect::<Result<Vec<_>, String>>()?;

        let device = &self.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);

        let make_module = |source: &ShaderSource| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(source.name()),
                source: wgpu::ShaderSource::Wgsl(source.text().into()),
            })
        };

        let mut compute = HashMap::new();
        for (&(name, layout, _), source) in COMPUTE_SHADERS.iter().zip(&sources) {
            let module = make_module(source);
            let pipeline_layout = match layout {
                ComputeLayout::Common => &self.compute_layout,
                ComputeLayout::Bake => &self.bake_layout,
                ComputeLayout::Raster => &self.raster_layout,
                ComputeLayout::TileScan => &self.tilescan_layout,
                ComputeLayout::TileDilate => &self.tiledilate_layout,
                ComputeLayout::WaterPeak => &self.water_peak_layout,
            };
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(pipeline_layout),
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
            compute.insert(name, pipeline);
        }

        let display_module = make_module(&sources[COMPUTE_SHADERS.len()]);
        let make_display = |label: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&self.display_layout),
                vertex: wgpu::VertexState {
                    module: &display_module,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &display_module,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let display = make_display("display_pipeline", self.target_format);
        let snapshot = make_display("snapshot_pipeline", self.snapshot_format);
        let dried_cache = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("dried_cache_pipeline"),
            layout: Some(&self.dried_cache_layout),
            module: &display_module,
            entry_point: Some("dried_cache_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(describe_error(&error.to_string(), &sources));
        }
        // ブラウザではスコープの結果を同期的に待てないので、後から届いたエラーをログへ出すだけにする。
        // pop は push と逆順に呼ぶ必要があるため、pop 自体はここで呼ぶ
        #[cfg(target_arch = "wasm32")]
        {
            let popped = scope.pop();
            wasm_bindgen_futures::spawn_local(async move {
                if let Some(error) = popped.await {
                    log::error!(
                        "WGSL のビルドに失敗: {}",
                        describe_error(&error.to_string(), &sources)
                    );
                }
            });
        }
        self.pipelines = Some(Pipelines {
            compute,
            display,
            snapshot,
            dried_cache,
        });
        self.dried_cache_dirty.store(true, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 表にあるのに書かないテクスチャは古い面が最新扱いになり、表にないのに書くテクスチャは結果が捨てられる
    /// (どちらもコンパイルは通る)
    #[test]
    fn wet_writes_match_shaders() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders");
        for &(name, _, writes) in COMPUTE_SHADERS {
            let source = std::fs::read_to_string(dir.join(name)).unwrap();
            let stored = ["dst_water", "dst_susp", "dst_dep"]
                .iter()
                .enumerate()
                .filter(|(_, dst)| source.contains(&format!("textureStore({dst},")))
                .fold(WRITES_NONE, |acc, (kind, _)| acc | (1 << kind));
            assert_eq!(stored, writes, "{name}");
        }
    }
}
