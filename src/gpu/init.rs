//! GpuCanvas の初期化(リソース生成)。
//!
//! テクスチャ(シミュ ping-pong・乾燥レイヤー array・紙ハイト・スナップショット)、
//! バッファ(params/splats/顔料 latent/顔料個性/レイヤー uniform)、bind group layout と
//! bind group、pipeline layout をまとめて確保して `GpuCanvas` を組み立てる。パイプライン本体は
//! WGSL の実行時ロード(H1)に委ねるため、ここでは `pipelines: None` で始める。

use super::{
    BASE_SLICES, DRIED_CACHE_FORMAT, GpuCanvas, LayerUniform, MAX_LAYERS, PAPER_SEED, SIM_FORMAT,
    TEX_KINDS, ViewUniform, tile_counts,
};
use eframe::egui_wgpu::wgpu;
use paint_core::load::MAX_BRUSH_CHUNKS;
use paint_core::paper;
use paint_core::sim::{CanvasSpec, MAX_SPLATS, SimParams, Splat, SplatHeader};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

impl GpuCanvas {
    /// `spec` = キャンバスの格子寸法(`CanvasSpec::validate` を通るもの)。全テクスチャ・バッファの
    /// 寸法がここで固定されるため、寸法の変更はインスタンスの作り直しで行う
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        shader_dir: PathBuf,
        spec: CanvasSpec,
    ) -> Self {
        Self::with_brush(device, queue, target_format, shader_dir, spec, None, true)
    }

    /// `brush_state` = 筆の中身のバッファ([`GpuCanvas::brush_buffer`])。Some なら別のキャンバスと
    /// 同じ筆を使い、None なら自前で作る。`readback` = このキャンバスが筆の中身を CPU へ読み戻すか
    /// (同じバッファを使うキャンバスのうち1つだけが読み戻し、置き換えもそのキャンバスから行う)
    pub fn with_brush(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        shader_dir: PathBuf,
        spec: CanvasSpec,
        brush_state: Option<wgpu::Buffer>,
        readback: bool,
    ) -> Self {
        // 読み戻し行の 256B 整列・タイル格子への割り切れが前提(呼び出し側で検査済みのはず)
        if let Err(e) = spec.validate() {
            panic!("{e}");
        }
        let (width, height) = (spec.width, spec.height);
        let make_texture = |label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SIM_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    // COPY_SRC は湿レイヤーの undo 退避(M6)でテクスチャ間コピーの読み元にするため
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let textures = [
            [make_texture("water_a"), make_texture("water_b")],
            [make_texture("susp_a"), make_texture("susp_b")],
            [make_texture("dep_a"), make_texture("dep_b")],
        ];
        let sim_views: [[wgpu::TextureView; 2]; TEX_KINDS] = std::array::from_fn(|kind| {
            std::array::from_fn(|i| {
                textures[kind][i].create_view(&wgpu::TextureViewDescriptor::default())
            })
        });

        // 湿レイヤーの 1 段 undo(M6): ストローク開始時に current の 3 テクスチャ(水 / 浮遊 /
        // 沈着)をここへ GPU 間コピーで退避し、Ctrl+Z で current へ書き戻す。表示専用でなく
        // コピーの読み元/書き先にしかならないので usage は COPY のみ(512² rgba32float × 3 = 12MB)
        let wet_backup: [wgpu::Texture; TEX_KINDS] = std::array::from_fn(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("wet_backup"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SIM_FORMAT,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });

        // 乾燥レイヤー(M2): texture array 1枚に MAX_LAYERS スライス。
        // 作成直後は wgpu がゼロ初期化する = 濃度ゼロ = multiply で無色(白)
        let dried_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dried_layers"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: MAX_LAYERS as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SIM_FORMAT,
            // COPY_SRC/DST は作品保存(M7)で乾燥レイヤーを読み戻し/書き戻しするため
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // 合成キャッシュ用: 全スライスを 2d array で / 焼き込み用: スライスごとの 2d ビュー
        let dried_array_view = dried_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let dried_slice_views: Vec<wgpu::TextureView> = (0..MAX_LAYERS as u32)
            .map(|slot| {
                dried_texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: slot,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        // 乾燥レイヤーの合成キャッシュ(display.wgsl の dried_cache_main が焼き、fs_main が読む)。
        // レンダ格子で持つ(乾燥スライスの縁を画素ごとに再構成した結果を下地へ固めるため)
        let dried_cache_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dried_cache"),
            size: wgpu::Extent3d {
                width: spec.render_width,
                height: spec.render_height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DRIED_CACHE_FORMAT,
            // COPY_SRC は下地への統合(merge_into_base)がキャッシュを下地へ写すため
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dried_cache_view =
            dried_cache_texture.create_view(&wgpu::TextureViewDescriptor::default());
        // 下地: 下の乾燥レイヤーを焼き固めた合成結果。キャッシュと同じ形式・同じレンダ格子の2スライス
        // (0 = 乗算 / 1 = KM)。has_base が立つまで読まれない
        let base_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dried_base"),
            size: wgpu::Extent3d {
                width: spec.render_width,
                height: spec.render_height,
                depth_or_array_layers: BASE_SLICES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DRIED_CACHE_FORMAT,
            // COPY_SRC/DST は統合時の書き込みと作品保存の読み戻し/書き戻し
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let base_view = base_texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let layers_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dried_layer_uniform"),
            size: std::mem::size_of::<LayerUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // 紙(M1d): CPU 生成の静的テクスチャ。ping-pong せず全パスから読み専用。
        // r = 紙ハイト / g, b = 混ざりムラの場2枚(diffuse.wgsl の mix_mottle)/ a = 未使用
        let paper_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("paper_height"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // ノイズはテクセル座標基準なので、寸法を変えても紙目の細かさは不変(M8 の「広い紙」)
        let texels: Vec<[f32; 4]> = paper::generate(width, height, PAPER_SEED)
            .into_iter()
            .zip(paper::generate_mottle(width, height, PAPER_SEED))
            .map(|(h, m)| [h, m[0], m[1], 0.0])
            .collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &paper_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 16),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let paper_view = paper_texture.create_view(&wgpu::TextureViewDescriptor::default());

        // 線画(M4.5a): 鉛筆・ペン・ハイライト各 r32float 1枚をレンダ格子で持つ。ping-pong せず、
        // linesplat.wgsl が read_write storage で直接インクを蓄積する。表示側は sampled として読む
        let make_line_texture = |label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: spec.render_width,
                    height: spec.render_height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    // COPY_SRC は作品保存(M7)で線画を読み戻すため
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        // [鉛筆, ペン, ハイライト] の順(LineTarget::index と一致)。ハイライトは M4.5c
        let line_textures = [
            make_line_texture("line_pencil"),
            make_line_texture("line_pen"),
            make_line_texture("line_highlight"),
        ];
        let line_views: [wgpu::TextureView; 3] = std::array::from_fn(|i| {
            line_textures[i].create_view(&wgpu::TextureViewDescriptor::default())
        });
        // 清書ペンのストローク開始時の複製。描いている1本はこれを下地に重ねる(linesplat.wgsl)
        let pen_base = make_line_texture("line_pen_base");
        let pen_base_view = pen_base.create_view(&wgpu::TextureViewDescriptor::default());

        // PNG スナップショット(H6): 画面と同じ見た目になるよう sRGB か否かを表示先に合わせる
        let snapshot_format = if target_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let snapshot_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("snapshot"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: snapshot_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let snapshot_view = snapshot_texture.create_view(&wgpu::TextureViewDescriptor::default());
        // rgba8 1 行 = 幅×4 バイト。シミュ幅は 64 の倍数なので copy の 256 バイト整列を満たす
        let snapshot_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snapshot_readback"),
            size: (spec.texels() * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sim_params"),
            size: std::mem::size_of::<SimParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let splat_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splats"),
            size: (std::mem::size_of::<SplatHeader>() + MAX_SPLATS * std::mem::size_of::<Splat>())
                as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let splat_chunks = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splat_chunks"),
            size: (MAX_BRUSH_CHUNKS as usize * std::mem::size_of::<SplatHeader>()
                + MAX_SPLATS * std::mem::size_of::<Splat>()) as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // 顔料+紙色の mixbox latent(M1c/M5c)。レイアウト = グローバル光学(紙/白/黒)+
        // パレット数 × 顔料ブロック。パレット枠は「乾燥レイヤー MAX_LAYERS 個 + 現行(live)1個」。
        // 乾かすたびに現行パレットの顔料ブロックを対応スロットへ焼き込む(M5c: レイヤーごとパレット
        // 記録)ため、顔料を後から編集しても乾燥済みレイヤーの色は変わらない。起動時は既定パレットで
        // 全スロットを埋める(display.wgsl の array<vec4f, LATENT_TOTAL> と対応)
        let palette = pigment::Palette::default_palette();
        let live_pigment_latents = palette.pigment_latents();
        let mut latents = [[0.0f32; 4]; super::LATENT_TOTAL];
        latents[..pigment::GLOBAL_LATENTS].copy_from_slice(&pigment::global_latents());
        for pal in 0..super::PALETTE_SLOTS {
            let base = pigment::GLOBAL_LATENTS + pal * pigment::PIGMENT_LATENTS;
            latents[base..base + pigment::PIGMENT_LATENTS].copy_from_slice(&live_pigment_latents);
        }
        let latents_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pigment_latents"),
            size: std::mem::size_of_val(&latents) as u64,
            // COPY_SRC は作品保存(M7)でレイヤーごとパレット(M5c)を読み戻すため
            usage: wgpu::BufferUsages::UNIFORM
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        queue.write_buffer(&latents_buffer, 0, bytemuck::cast_slice(&latents));

        // 顔料個性(M3): ρ/ω/γ。compute の binding 9 に渡す。M5 でランタイム編集可能(全レイヤー共通)
        let physics = palette.physics_uniform();
        let physics_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pigment_physics"),
            size: std::mem::size_of_val(&physics) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&physics_buffer, 0, bytemuck::cast_slice(&physics));

        // パン/ズーム(M6): display 専用のビューポート変換 uniform。既定は全体表示(zoom=1)。
        // フレームごとに CanvasCallback が現在のビュー状態を書き込む
        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view_transform"),
            size: std::mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&view_buffer, 0, bytemuck::bytes_of(&ViewUniform::default()));

        // アクティブタイル(M6): タイルごとの計算有効フラグ(u32 × タイル総数)。
        // raw = tilescan の生フラグ、active = tiledilate で1タイル膨張した最終フラグ。
        // シミュ各パス(binding 11)と display(binding 12)が active を読む。
        // active の値は TILE_COLD / TILE_COPY / TILE_ACTIVE(prelude.rs)。
        // シミュが進むフレームは tilescan が全要素を書き直すので初期値は問わない(zero 初期化のまま)
        let tiles = tile_counts(&spec);
        let num_tiles = tiles[0] * tiles[1];
        let tile_flags_size = (num_tiles as usize * std::mem::size_of::<u32>()) as u64;
        let raw_active_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile_raw_active"),
            size: tile_flags_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let active_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile_active"),
            size: tile_flags_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // ping-pong の2枚が食い違っているかもしれないタイル(1=食い違いうる)。tiledilate が読み書きし、
        // フレーム外で全面を書き替える操作(乾かす・Fast Dry など)の後は CPU が全タイル 1 にする。
        // 作成直後は2枚ともゼロで一致しているので 0 のまま
        let tile_dirty_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile_dirty"),
            size: tile_flags_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampled_entry =
            |binding: u32, visibility: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
                binding,
                visibility,
                ty: wgpu::BindingType::Texture {
                    // rgba32float はフィルタ不可(シェーダー側は textureLoad で読む)
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
        let storage_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: SIM_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let buffer_entry =
            |binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BufferBindingType| {
                wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }
            };

        // 全 compute パス共通のレイアウト。binding は common.wgsl のコメントと対応:
        // 0/1 = 水 src/dst, 2/3 = 浮遊 src/dst, 4/5 = 沈着 src/dst, 6 = params, 7 = splats,
        // 8 = 紙ハイト(M1d、静的), 9 = 顔料個性 ρ/ω/γ(M3、静的),
        // 10 = 清書ペンの線画(M4.5b、透水率の境界。velocity/diffuse だけが読む。他パスは宣言せず素通し)、
        // 11 = アクティブタイル、12/13 = 塗る筆の中身と受け渡しの集計(splat / brush だけが宣言する)
        let compute_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sim_bgl"),
            entries: &[
                sampled_entry(0, wgpu::ShaderStages::COMPUTE),
                storage_entry(1),
                sampled_entry(2, wgpu::ShaderStages::COMPUTE),
                storage_entry(3),
                sampled_entry(4, wgpu::ShaderStages::COMPUTE),
                storage_entry(5),
                buffer_entry(
                    6,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    7,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                sampled_entry(8, wgpu::ShaderStages::COMPUTE),
                buffer_entry(
                    9,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                sampled_entry(10, wgpu::ShaderStages::COMPUTE),
                // アクティブタイル(M6): タイル有効フラグ。各シミュパスが読み、非アクティブを素通しする
                buffer_entry(
                    11,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                // 塗る筆の中身と、筆と紙が受け渡した量の集計(splat が読み・足し、brush が更新する)
                buffer_entry(
                    12,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: false },
                ),
                buffer_entry(
                    13,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: false },
                ),
            ],
        });

        // 表示は 3 テクスチャ + params(H4 の表示モード分岐)+ 顔料 latent(M1c の mixbox 混色)
        // + 紙ハイト(M1d、表示モード 6)+ 乾燥レイヤー array + レイヤー uniform(M2)
        let display_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("display_bgl"),
            entries: &[
                sampled_entry(0, wgpu::ShaderStages::FRAGMENT),
                sampled_entry(1, wgpu::ShaderStages::FRAGMENT),
                sampled_entry(2, wgpu::ShaderStages::FRAGMENT),
                buffer_entry(
                    3,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    4,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BufferBindingType::Uniform,
                ),
                sampled_entry(5, wgpu::ShaderStages::FRAGMENT),
                // 線画(M4.5a): 鉛筆(8)・ペン(9)の r32float。合成で色の上に重ねる
                sampled_entry(8, wgpu::ShaderStages::FRAGMENT),
                sampled_entry(9, wgpu::ShaderStages::FRAGMENT),
                // ハイライト(M4.5c): 不透明白。合成の最後に mix(色, 白, ハイライト)
                sampled_entry(10, wgpu::ShaderStages::FRAGMENT),
                // ビューポート変換(M6): パン/ズーム。fs_main が画面 uv → キャンバス uv に使う
                buffer_entry(
                    11,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BufferBindingType::Uniform,
                ),
                // アクティブタイル(M6): 表示モード 7 の可視化でタイル有効フラグを読む
                buffer_entry(
                    12,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                // 乾燥レイヤーの合成キャッシュ(dried_cache_main が焼く)
                sampled_entry(13, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        // 乾燥レイヤーの合成キャッシュを焼く compute(display.wgsl の dried_cache_main):
        // params(3)・latents(4)・乾燥レイヤー(6)・レイヤー構成(7)・下地(15)を読み、キャッシュ(14)へ書く
        let dried_cache_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dried_cache_bgl"),
            entries: &[
                buffer_entry(
                    3,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    4,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                buffer_entry(
                    7,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: DRIED_CACHE_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });

        // bake(M2)専用レイアウト: 共通の 0..6, 8 + 乾燥レイヤースライス 9(splats の 7 は不要)。
        // 書き込み先スライスが焼き込みごとに変わるため、bind group はボタン押下時に組む
        let bake_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bake_bgl"),
            entries: &[
                sampled_entry(0, wgpu::ShaderStages::COMPUTE),
                storage_entry(1),
                sampled_entry(2, wgpu::ShaderStages::COMPUTE),
                storage_entry(3),
                sampled_entry(4, wgpu::ShaderStages::COMPUTE),
                storage_entry(5),
                buffer_entry(
                    6,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                sampled_entry(8, wgpu::ShaderStages::COMPUTE),
                storage_entry(9),
            ],
        });

        // ラスタ線画(M4.5a): 対象の線画テクスチャ(read_write)+ params + splats + 紙ハイト + ペンの下地。
        // 描画先(鉛筆 / ペン)は bind group を差し替えて選ぶ(パイプラインは1本)
        let raster_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("raster_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::ReadWrite,
                        format: wgpu::TextureFormat::R32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                buffer_entry(
                    1,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    2,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                sampled_entry(3, wgpu::ShaderStages::COMPUTE),
                sampled_entry(4, wgpu::ShaderStages::COMPUTE),
            ],
        });

        // アクティブタイル走査(M6、tilescan): 水・浮遊顔料(read)+ params + splats + raw_active(write)。
        // 水・浮遊顔料の最新の面を src として読むので bind group は current の値ごと
        let tilescan_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tilescan_bgl"),
            entries: &[
                sampled_entry(0, wgpu::ShaderStages::COMPUTE),
                sampled_entry(2, wgpu::ShaderStages::COMPUTE),
                buffer_entry(
                    3,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    4,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                buffer_entry(
                    5,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: false },
                ),
            ],
        });

        // アクティブタイル膨張(M6、tiledilate): raw_active(read)→ active(write)、dirty(read_write)
        let tiledilate_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tiledilate_bgl"),
            entries: &[
                buffer_entry(
                    0,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: true },
                ),
                buffer_entry(
                    1,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: false },
                ),
                // common.wgsl の pressure_curve が params を参照するため束ねる(このパスでは未使用)
                buffer_entry(
                    2,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Uniform,
                ),
                buffer_entry(
                    3,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::BufferBindingType::Storage { read_only: false },
                ),
            ],
        });

        let brush = super::brush::GpuBrush::new(device, brush_state, readback);
        // current の値ごと: 3枚それぞれ src = 最新の面 / dst = もう片方
        let make_compute_bg = |current: usize| {
            let mut entries = Vec::new();
            for (kind, pair) in sim_views.iter().enumerate() {
                let src = (current >> kind) & 1;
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
                resource: params_buffer.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 7,
                resource: splat_buffer.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(&paper_view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 9,
                resource: physics_buffer.as_entire_binding(),
            });
            // 清書ペンの線画(M4.5b): velocity/diffuse が透水率の境界として読む。
            // ping-pong しないので src/dst に依らず固定([1] = ペン)
            entries.push(wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(&line_views[1]),
            });
            // アクティブタイル(M6): タイル有効フラグ。src/dst に依らず固定
            entries.push(wgpu::BindGroupEntry {
                binding: 11,
                resource: active_buffer.as_entire_binding(),
            });
            // 塗る筆(src/dst に依らず固定)
            entries.push(wgpu::BindGroupEntry {
                binding: 12,
                resource: brush.state.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 13,
                resource: brush.flow.as_entire_binding(),
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sim_bg"),
                layout: &compute_bgl,
                entries: &entries,
            })
        };
        let compute_bind_groups = std::array::from_fn(make_compute_bg);

        let make_display_bg = |current: usize| {
            let mut entries = Vec::new();
            for (kind, pair) in sim_views.iter().enumerate() {
                entries.push(wgpu::BindGroupEntry {
                    binding: kind as u32,
                    resource: wgpu::BindingResource::TextureView(&pair[(current >> kind) & 1]),
                });
            }
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: params_buffer.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 4,
                resource: latents_buffer.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&paper_view),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(&line_views[0]),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(&line_views[1]),
            });
            // ハイライト(M4.5c): 合成の最後に白を重ねる
            entries.push(wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(&line_views[2]),
            });
            // ビューポート変換(M6): パン/ズーム
            entries.push(wgpu::BindGroupEntry {
                binding: 11,
                resource: view_buffer.as_entire_binding(),
            });
            // アクティブタイル(M6): 表示モード 7 の可視化
            entries.push(wgpu::BindGroupEntry {
                binding: 12,
                resource: active_buffer.as_entire_binding(),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 13,
                resource: wgpu::BindingResource::TextureView(&dried_cache_view),
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("display_bg"),
                layout: &display_bgl,
                entries: &entries,
            })
        };
        let display_bind_groups = std::array::from_fn(make_display_bg);

        let dried_cache_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dried_cache_bg"),
            layout: &dried_cache_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: latents_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&dried_array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: layers_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: wgpu::BindingResource::TextureView(&dried_cache_view),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: wgpu::BindingResource::TextureView(&base_view),
                },
            ],
        });

        // ラスタ線画(M4.5a): 描画先(鉛筆 / ペン)ごとの bind group。線画は ping-pong しない
        // ので current に依存せず固定。paper_view は鉛筆の粒状変調に使う
        let make_raster_bg = |i: usize, label: &str| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &raster_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&line_views[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: params_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: splat_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&paper_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&pen_base_view),
                    },
                ],
            })
        };
        let raster_bind_groups = [
            make_raster_bg(0, "raster_pencil_bg"),
            make_raster_bg(1, "raster_pen_bg"),
            make_raster_bg(2, "raster_highlight_bg"),
        ];

        // アクティブタイル走査: 水・浮遊顔料の最新の面(current の値ごと)を読んで raw_active を書く。
        // 水・浮遊顔料のビューを 0/2 に、params/splats/raw を 3/4/5 に
        let make_tilescan_bg = |current: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tilescan_bg"),
                layout: &tilescan_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&sim_views[0][current & 1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(
                            &sim_views[1][(current >> 1) & 1],
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: params_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: splat_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: raw_active_buffer.as_entire_binding(),
                    },
                ],
            })
        };
        let tilescan_bind_groups = std::array::from_fn(make_tilescan_bg);

        // アクティブタイル膨張(M6): raw_active → active(バッファ固定なので1つ)
        let tiledilate_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tiledilate_bg"),
            layout: &tiledilate_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: raw_active_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: active_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: tile_dirty_buffer.as_entire_binding(),
                },
            ],
        });

        let compute_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sim_pipeline_layout"),
            bind_group_layouts: &[Some(&compute_bgl)],
            immediate_size: 0,
        });
        let display_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("display_pipeline_layout"),
            bind_group_layouts: &[Some(&display_bgl)],
            immediate_size: 0,
        });
        let dried_cache_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dried_cache_pipeline_layout"),
            bind_group_layouts: &[Some(&dried_cache_bgl)],
            immediate_size: 0,
        });
        let bake_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bake_pipeline_layout"),
            bind_group_layouts: &[Some(&bake_bgl)],
            immediate_size: 0,
        });
        let raster_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("raster_pipeline_layout"),
            bind_group_layouts: &[Some(&raster_bgl)],
            immediate_size: 0,
        });
        let tilescan_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tilescan_pipeline_layout"),
            bind_group_layouts: &[Some(&tilescan_bgl)],
            immediate_size: 0,
        });
        let tiledilate_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tiledilate_pipeline_layout"),
            bind_group_layouts: &[Some(&tiledilate_bgl)],
            immediate_size: 0,
        });

        let canvas = Self {
            shader_dir,
            target_format,
            spec,
            tiles,
            textures,
            sim_views,
            wet_backup,
            paper_view,
            compute_bind_groups,
            display_bind_groups,
            params_buffer,
            splat_buffer,
            splat_chunks,
            latents_buffer,
            physics_buffer,
            view_buffer,
            live_pigment_latents,
            compute_layout,
            display_layout,
            dried_cache_bind_group,
            dried_cache_layout,
            dried_cache_dirty: AtomicBool::new(true),
            dried_cache_key: None,
            dried_texture,
            dried_slice_views,
            dried_cache_texture,
            base_texture,
            has_base: false,
            layers_buffer,
            bake_bgl,
            bake_layout,
            line_textures,
            pen_base,
            line_full_dispatch: false,
            raster_bind_groups,
            raster_layout,
            tilescan_bind_groups,
            tiledilate_bind_group,
            tile_dirty_buffer,
            num_tiles,
            tilescan_layout,
            tiledilate_layout,
            layers: Vec::new(),
            layer_palettes: Vec::new(),
            brush,
            pipelines: None,
            current: 0,
            snapshot_format,
            snapshot_texture,
            snapshot_view,
            snapshot_buffer,
            clear_texture: device.features().contains(wgpu::Features::CLEAR_TEXTURE),
            journal: std::sync::Mutex::new(None),
            params_written: std::sync::Mutex::new(bytemuck::Zeroable::zeroed()),
        };
        // テクスチャ・バッファは wgpu が作成時にゼロ初期化する(= 乾いた白い紙・線なし)。
        // レイヤー uniform だけ空の構成で明示的に書いておく
        canvas.sync_layers_quiet(queue);
        canvas
    }
}
