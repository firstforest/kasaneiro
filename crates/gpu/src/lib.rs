//! wgpu リソース管理(シミュレーションテクスチャ・compute / 表示パイプライン・WGSL の実行時ロード)。
//!
//! 乾燥レイヤーは RGB でなく顔料濃度のまま texture array に持つので、表示は毎フレーム
//! 混色エンジン(`mix`)で発色でき、合成方式を変えてもレイヤーデータを作り直さずに済む。
//!
//! ping-pong の反転はテクスチャごと。`current` が 3 枚それぞれの最新の面を 1 ビットずつ持ち
//! ([`WetWrites`] と同じビット)、各 compute パスは 3 枚の最新の面を読んで、自分が変える
//! テクスチャだけをもう片方の面へ書き、その分だけ反転する。どのパスがどれを書くかは
//! `COMPUTE_SHADERS` が正典。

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

pub use frame::Frame;
use gpu_wire::LayerUniform;
pub use gpu_wire::{BASE_SLICES, ViewUniform};
use layers::{DriedLayer, LayerStack, MAX_LAYERS, SlotMoves};
use prelude::MIX_DATA_VEC4S;
pub use readback::Readback;
pub use wgpu;
pub use work::WorkTextures;

/// 右パネルの幅に 1 テクセル ≒ 1 画面 px で収まる大きさ
pub const MIX_CANVAS_SIZE: u32 = 256;

/// 混色皿: 右パネルに置く小さな湿レイヤー。筆の中身のバッファを本体と共有する
pub const MIX_CANVAS: CanvasSpec = CanvasSpec::square(MIX_CANVAS_SIZE);

/// 線画の引き直し(rasterize_line)で1回の dispatch に渡す連続 splat の数。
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

/// レイアウトは common.wgsl のコメントと対応
const SIM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// 値は 0..1 の反射率・透過率なので半精度で足りる
const DRIED_CACHE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// ping-pong するテクスチャの種類数(水 / 浮遊顔料 / 沈着顔料)
const TEX_KINDS: usize = 3;

/// 「紙を作り直す」UI を足すならここをフィールド化する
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
}

/// 湿レイヤー3枚([水, 浮遊, 沈着])のうち、パスが dst へ書くものの集合(ビット = テクスチャの種類)。
/// `GpuCanvas::current` も同じビットで「最新の面」を持ち、パスを積むたびに書いた分を反転する
type WetWrites = usize;
const WRITES_NONE: WetWrites = 0;
const WRITES_WATER: WetWrites = 1 << 0;
const WRITES_SUSP: WetWrites = 1 << 1;
const WRITES_DEP: WetWrites = 1 << 2;
const WRITES_ALL: WetWrites = WRITES_WATER | WRITES_SUSP | WRITES_DEP;
/// bind group をこの数だけ作る
const PARITIES: usize = 1 << TEX_KINDS;

/// compute パイプラインの定義表。**シェーダー追加 = ここに1行**(実行順は encode_frame() 側)。
/// 書くテクスチャはシェーダーの `textureStore` と揃える
/// (ずれると古い面が最新扱いになる。`wet_writes_match_shaders` が検査する)。
/// アクティブタイルの COPY が1フレームで3枚とも揃うのは、シミュが進むフレームに必ず
/// 3枚とも書くパス(splat か transfer)が入るため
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
    ("linesplat.wgsl", ComputeLayout::Raster, WRITES_NONE),
    ("linexform.wgsl", ComputeLayout::Raster, WRITES_NONE),
    ("tilescan.wgsl", ComputeLayout::TileScan, WRITES_NONE),
    ("tiledilate.wgsl", ComputeLayout::TileDilate, WRITES_NONE),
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
    /// display と同じシェーダーをスナップショット用フォーマットで焼く
    snapshot: wgpu::RenderPipeline,
    dried_cache: wgpu::ComputePipeline,
}

impl Pipelines {
    /// 未登録名(タイプミス)は開発時に落として気付けるよう panic する
    fn compute(&self, name: &str) -> &wgpu::ComputePipeline {
        self.compute.get(name).unwrap_or_else(|| {
            panic!("compute パイプライン {name} が未登録です(COMPUTE_SHADERS を確認)")
        })
    }
}

/// 通常ビルドは実行時ロード(ホットリロード)のままにして試行錯誤の速度を守る。
/// Web 版はファイルを読めないので常に埋め込む
#[cfg(any(feature = "embed-assets", target_arch = "wasm32"))]
static EMBEDDED_SHADERS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../assets/shaders");

/// map_async の結果を受け取る(コールバックが届くまで待つ)
#[cfg(not(target_arch = "wasm32"))]
fn recv_mapped<T>(rx: &std::sync::mpsc::Receiver<T>) -> Result<T, String> {
    rx.recv()
        .map_err(|e| format!("map コールバックが届きません: {e}"))
}

/// ブラウザでは map_async のコールバックがイベントループに戻るまで届かず、待つとタブが固まる。
/// まだ届いていなければ Err にする(同期の読み戻しは Web 版では使えない)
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
    /// 寸法の変更はキャンバスの作り直し(app::recreate_canvas)
    spec: CanvasSpec,
    /// common.wgsl の tile_counts と一致する
    tiles: [u32; 2],
    textures: [[wgpu::Texture; 2]; TEX_KINDS],
    /// bake の bind group をボタン押下時に組むため保持
    sim_views: [[wgpu::TextureView; 2]; TEX_KINDS],
    /// 湿レイヤーの 1 段 undo: ストローク開始時に current の [水, 浮遊, 沈着] を退避する。
    /// GPU 間コピー専用(bind しない)
    wet_backup: [wgpu::Texture; TEX_KINDS],
    paper_view: wgpu::TextureView,
    /// 添字 = `current`
    compute_bind_groups: [wgpu::BindGroup; PARITIES],
    /// 添字 = `current`
    display_bind_groups: [wgpu::BindGroup; PARITIES],
    params_buffer: wgpu::Buffer,
    splat_buffer: wgpu::Buffer,
    /// 塗る筆の受け渡しの塊ごとの「ヘッダ + splat 列」を並べて置く所。
    /// encode_frame が塊ごとに splat_buffer の先頭へコピーして splat → brush パスを回す
    splat_chunks: wgpu::Buffer,
    /// display の binding 4
    /// `mix::global_data` + パレット PALETTE_SLOTS 個 × `mix::palette_data`
    mix_buffer: wgpu::Buffer,
    /// 顔料個性 ρ/ω/γ/μ。compute の binding 9
    physics_buffer: wgpu::Buffer,
    /// display の binding 11
    view_buffer: wgpu::Buffer,
    /// 乾かすとき dried スロットへ焼き込む
    live_mix: [[f32; 4]; mix::PIGMENT_VEC4S],
    compute_layout: wgpu::PipelineLayout,
    display_layout: wgpu::PipelineLayout,
    /// キャッシュテクスチャ自体はここが保持する
    dried_cache_bind_group: wgpu::BindGroup,
    dried_cache_layout: wgpu::PipelineLayout,
    /// 乾燥レイヤーの中身・並び・可視性・記録パレット・シェーダーが変わったときに立てる。
    /// sync_layers が &self なので atomic にしている
    dried_cache_dirty: AtomicBool,
    /// 最後にキャッシュを焼いたときの (pigment_density のビット列, compose_mode, edge_aa のビット列)。
    /// SimParams のうちキャッシュに効くのはこの3つ
    dried_cache_key: Option<(u32, u32, u32)>,
    /// スライス = レイヤースロット、rgba = 4顔料濃度
    dried_texture: wgpu::Texture,
    dried_slice_views: Vec<wgpu::TextureView>,
    dried_cache_texture: wgpu::Texture,
    /// 2スライス: 0 = 乗算 / 1 = KM
    base_texture: wgpu::Texture,
    layers_buffer: wgpu::Buffer,
    bake_bgl: wgpu::BindGroupLayout,
    bake_layout: wgpu::PipelineLayout,
    /// [鉛筆, ペン, ハイライト]。r32float・レンダ格子・ping-pong しない
    line_textures: [wgpu::Texture; 3],
    /// 線画1枚の複製の置き場。清書ペンのストロークを描き始めたときのペン層を置き(linesplat.wgsl は
    /// 描いている1本をこれに重ねるので、1本の中は均一な濃さのまま、別のストロークと重なった所だけ
    /// 濃くなる)、範囲の変形では変形を始めたときの対象の層を置く(linexform.wgsl の元の絵)。
    /// ストロークと変形は同時に進まないので1枚で足りる
    pen_base: wgpu::Texture,
    /// splat の足跡の範囲でなく全面で回す(検査・計測用。false が通常)
    pub(crate) line_full_dispatch: bool,
    /// LineLayer::index の順
    raster_bind_groups: [wgpu::BindGroup; 3],
    raster_layout: wgpu::PipelineLayout,
    /// 実体のバッファ(raw_active / active)は bind group が保持する。
    /// 水・浮遊顔料の最新の面を読むので `current` で引く
    tilescan_bind_groups: [wgpu::BindGroup; PARITIES],
    tiledilate_bind_group: wgpu::BindGroup,
    /// ping-pong の2枚が食い違いうるタイルのフラグ(u32 × num_tiles)。
    /// 0 のタイルはシミュの各パスが書き込みごと省くので、2枚を揃えずに書き替える操作の後は
    /// [`GpuCanvas::mark_tiles_dirty`] で全タイル 1 にする
    tile_dirty_buffer: wgpu::Buffer,
    num_tiles: u32,
    tilescan_layout: wgpu::PipelineLayout,
    tiledilate_layout: wgpu::PipelineLayout,
    /// 乾いた層の重なり。中身は dried_texture のスライス(slot)、記録パレットの色は mix_buffer の枠にある
    layers: LayerStack,
    /// 正典は GPU。CPU は読み戻した値を表示と操作の起点に使う
    brush: brush::GpuBrush,
    /// シェーダーが一度も通っていない/壊れている間は None(描画をスキップして継続)
    pipelines: Option<Pipelines>,
    /// 湿レイヤー3枚それぞれの最新の面(ビット = テクスチャの種類、[`WetWrites`] と同じ並び)
    current: usize,
    /// スナップショット用のオフスクリーンターゲットと読み戻しバッファ
    snapshot_format: wgpu::TextureFormat,
    snapshot_texture: wgpu::Texture,
    snapshot_view: wgpu::TextureView,
    snapshot_buffer: wgpu::Buffer,
    clear_texture: bool,
    /// 制作過程の記録(`journal` crate)。Some の間、このキャンバスの絵を変える命令をすべて足す。
    /// &self の操作からも足すので Mutex にしている
    journal: Mutex<Option<Journal>>,
    /// params バッファへ最後に書いたパラメータ(フレームの外の操作はこの値で走る。記録の起点に残す)
    params_written: Mutex<SimParams>,
}

impl GpuCanvas {
    /// 記録中なら、制作過程の記録へ命令を足す
    fn rec(&self, record: impl FnOnce(&mut Journal)) {
        if let Some(journal) = self.journal.lock().unwrap().as_mut() {
            record(journal);
        }
    }

    /// params バッファを書く(フレームと線画の引き直しの共通経路。最後に書いた値を覚えておく)
    pub(crate) fn write_params(&self, params: &SimParams) {
        self.queue
            .write_buffer(&self.params_buffer, 0, bytemuck::bytes_of(params));
        *self.params_written.lock().unwrap() = *params;
    }

    /// いまの状態を起点に、制作過程の記録を始める(前の記録は捨てる)。`palette` / `brush` は
    /// いま GPU に入っているパレットと筆の中身、`base` は起点が白紙でなく作品の状態かどうか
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

    /// 制作過程の記録を差し替える(保存してあった記録の続きを書くとき。None で記録をやめる)
    pub fn set_journal(&mut self, journal: Option<Journal>) {
        *self.journal.lock().unwrap() = journal;
    }

    /// ここまでの制作過程の記録(ファイルへ書く形)。記録していなければ None
    pub fn journal_bytes(&self) -> Option<Vec<u8>> {
        self.journal.lock().unwrap().as_ref().map(Journal::to_bytes)
    }

    /// 記録したシミュレーションのステップ数の合計。記録していなければ None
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

    /// 合成キャッシュ・下地・線画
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

    /// 乾燥レイヤーも全て破棄する(スロットは焼き込み時に上書きされるためテクスチャ自体はクリア不要)。
    /// 作成直後のテクスチャは wgpu がゼロ初期化するので、new() からは呼ばない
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

    /// 乾いた層・線画には触れない
    pub fn clear_wet(&self) {
        self.rec(|j| j.op(&Op::ClearWet));
        let textures: Vec<&wgpu::Texture> = self.textures.iter().flatten().collect();
        self.zero_textures(&textures);
        self.mark_tiles_dirty();
    }

    /// `CLEAR_TEXTURE` が使えるデバイス(main.rs がアダプタ対応時に要求する)では GPU 上の clear_texture、
    /// 使えなければゼロ埋めのバイト列を write_texture する(寸法・形式はテクスチャごとに異なる)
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

    /// 水彩ストローク開始(Down)時に呼ぶ。この後のフレームで splat + シミュが current を書き替える前の
    /// 状態を捉える
    pub fn backup_wet(&self) {
        self.rec(|j| j.op(&Op::BackupWet));
        self.copy_wet("wet_backup", true);
    }

    /// current に書くので ping-pong の parity に依らず、次フレームの表示・シミュがここから続く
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

    /// Undo で対象を再ラスタライズする前に呼ぶ
    pub fn clear_line(&self, target: LineLayer) {
        self.rec(|j| j.op(&Op::ClearLine(target.index() as u8)));
        self.zero_textures(&[&self.line_textures[target.index()]]);
    }

    pub fn snapshot_pen_base(&self) {
        self.snapshot_line_base(LineLayer::Pen);
    }

    /// 変形を始める前に呼ぶ
    pub fn snapshot_line_base(&self, target: LineLayer) {
        self.rec(|j| j.op(&Op::SnapshotLineBase(target.index() as u8)));
        self.snapshot_line_base_quiet(target);
    }

    /// [`Self::snapshot_line_base`] の本体(記録には足さない。別の操作の内側から呼ぶ)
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

    /// 元の絵は変えないので、同じ複製に対して何度でも掛け直せる(ドラッグ中のプレビュー)。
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

    /// [`Self::apply_line_transform`] の本体(記録には足さない)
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

    /// 1ストロークを、同じパラメータで引く区間ごとに引き直す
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

    /// 1ストロークを線画テクスチャへ引き直す(Undo/Redo)。保存済みの実効パラメータで回すので、
    /// 現在のスライダー値に依らず過去の線の形が保たれる。塊([`LINE_REDRAW_CHUNK`] 個)ごとに
    /// 足跡を覆う範囲だけ dispatch する。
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

    /// 直前の [`Self::rasterize_line`] と同じストロークの続き。ペンの下地は描き始めのまま使う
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
        // 足跡がキャンバスの外の塊は回さない
        let mut bytes = Vec::new();
        let mut segments = Vec::new();
        // 全面で回すときは範囲が狭まらないので、塊は splat バッファに入るだけ大きくする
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

    /// 筆を共有する別のキャンバスの [`Self::step`] が筆の中身を変えたら、このキャンバスの `step` の前に呼ぶ。
    /// 版を進めるだけで、読み戻しのコピーはこのキャンバスの `step` が積む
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

    /// 全タイルを「ping-pong の2枚が食い違いうる」にする。次にシミュが進むフレームで全タイルが
    /// 一度コピーされて2枚が揃う。current 側だけを書き替える操作(乾かす・Fast Dry・再湿潤・
    /// 湿レイヤーの undo・作品読込・全部消す)の後に呼ぶ。write_buffer なので次の submit の前に効く
    pub(crate) fn mark_tiles_dirty(&self) {
        let ones = vec![1u32; self.num_tiles as usize];
        self.queue
            .write_buffer(&self.tile_dirty_buffer, 0, bytemuck::cast_slice(&ones));
    }

    /// 重ね順・表示・濃度倍率を置き換える(制作過程の記録の再生)
    pub(crate) fn arrange_layers(&mut self, layers: Vec<DriedLayer>) -> Result<(), String> {
        self.layers.arrange(layers)?;
        self.sync_layers();
        Ok(())
    }

    fn sync_layers(&self) {
        self.rec(|j| j.op(&Op::Layers(self.layers.layers().to_vec())));
        self.sync_layers_quiet();
    }

    /// [`Self::sync_layers`] の本体(記録には足さない。乾かす・統合・削除の内側から呼ぶ)
    fn sync_layers_quiet(&self) {
        let uniform = LayerUniform::new(self.layers.layers(), self.layers.has_base(), 0);
        self.queue
            .write_buffer(&self.layers_buffer, 0, bytemuck::bytes_of(&uniform));
        self.dried_cache_dirty.store(true, Ordering::Relaxed);
    }

    /// 乗算・KM の両方式について「今の下地(なければ紙)+下の count 枚」の合成結果を焼くので
    /// 見た目は変わらない。焼いた層の並べ替え・表示切替・記録パレットは失われ、非表示だった層は消える。
    /// 残った層は重ね順のままスロット 0.. へ詰め直す(layer_palettes の添字 = slot を保つ)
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

    /// 層の中身を `moves` のとおりにスロット間で写してから `next` に置き換える。
    /// 記録パレットの色を GPU の混色の枠へ書き直す(CPU の記録パレットが正典)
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

    /// display.wgsl の dried_cache_main。レンダ格子を 8×8 の workgroup で覆う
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

    /// 現行(live)パレットを GPU へ反映する。顔料個性(physics)は湿シミュ専用なので丸ごと書き替え、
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

    /// これ以降に顔料を編集しても、このレイヤーは記録時の色のまま表示される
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

    /// 湿レイヤーの顔料を新しい乾燥レイヤーへ焼き込んで湿レイヤーを解放する(フレーム外の即時 submit)。
    /// `palette` を CPU 側にも記録し、layer_palettes の不変条件をこの関数内に閉じる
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

    /// 水だけ除去(浮遊顔料はその場で沈着)。焼き込みはしない
    pub fn fast_dry(&mut self) -> Result<(), String> {
        self.run_oneshot("fastdry_pass", "fastdry.wgsl")?;
        self.rec(|j| j.op(&Op::FastDry));
        Ok(())
    }

    /// キャンバス全面を再湿潤(水 += rewet_water)
    pub fn rewet(&mut self) -> Result<(), String> {
        self.run_oneshot("rewet_pass", "rewet.wgsl")?;
        self.rec(|j| j.op(&Op::Rewet));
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

    /// 失敗したら Err(表示用メッセージ) を返し、直前の正常なパイプラインを保持する。
    pub fn rebuild_pipelines(&mut self) -> Result<(), String> {
        // 読込失敗で早期 return してもエラースコープを pop し損ねないよう、
        // スコープを push する前に全シェーダーを読み切る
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
                // binding 9 = 乾燥レイヤースライス
                ComputeLayout::Bake => &self.bake_layout,
                ComputeLayout::Raster => &self.raster_layout,
                ComputeLayout::TileScan => &self.tilescan_layout,
                ComputeLayout::TileDilate => &self.tiledilate_layout,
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
        // 画面用とスナップショット用の2フォーマットで作る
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
        // ブラウザではスコープの結果を同期的に待てない(待つとイベントループが止まる)ので、
        // 後から届いたエラーをログへ出すだけにする。pop は push と逆順に呼ぶ必要があるため、
        // pop 自体はここで呼び、結果の待ちだけを後へ回す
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

    /// COMPUTE_SHADERS の「書くテクスチャ」が、シェーダーの textureStore の書き先と一致する。
    /// 表にあるのに書かないテクスチャは古い面が最新扱いになり、表にないのに書くテクスチャは
    /// 最新の面を上書きできずに結果が捨てられる(どちらもコンパイルは通る)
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
