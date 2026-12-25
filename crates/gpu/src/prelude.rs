//! Rust と WGSL で共有する定数と、それを WGSL の const として生成するプレリュード。
//! WGSL 側はここの名前を参照し、値をベタ書きしない。

use canvas::CanvasSpec;

/// texture array のスライス数として固定確保する。display.wgsl の visible_mask が u32 なので 32 が上限、
/// LayerUniform.order を vec4u 単位で詰めるため 4 の倍数に限る
pub use layers::MAX_LAYERS;

pub use gpu_wire::LIVE_PALETTE;

/// 混色の uniform の vec4 の個数(地の色 + パレット枠)
pub(crate) const MIX_DATA_VEC4S: usize =
    mix::GLOBAL_VEC4S + gpu_wire::PALETTE_SLOTS * mix::PIGMENT_VEC4S;

/// プレリュードに続けて本体 `name` の前に連結するファイル
pub fn shared_shaders(name: &str) -> &'static [&'static str] {
    if name == "display.wgsl" {
        &["common.wgsl", mix::SHADER]
    } else {
        &["common.wgsl"]
    }
}

pub const TILE_SIZE: u32 = 16;

/// タイルの状態(tiledilate が active 配列に書く値)。
/// COLD = ping-pong の2枚が一致していて計算も不要 → シミュの各パスは何も書かずに戻る。
/// COPY = 計算は不要だが2枚が食い違いうる → 3テクスチャを素通しでコピーして2枚を揃える。
/// ACTIVE = 濡れている/ブラシが触れる → 計算する
pub const TILE_COLD: u32 = 0;
pub const TILE_COPY: u32 = 1;
pub const TILE_ACTIVE: u32 = 2;

pub fn tile_counts(spec: &CanvasSpec) -> [u32; 2] {
    [spec.width / TILE_SIZE, spec.height / TILE_SIZE]
}

/// common.wgsl より前に連結する。TILES_X / TILES_Y / RENDER_SCALE はキャンバスの仕様で決まるので
/// ファイルでなく Rust が生成する
pub fn shader_prelude(spec: &CanvasSpec) -> String {
    let [tiles_x, tiles_y] = tile_counts(spec);
    format!(
        "const TILE_SIZE: u32 = {TILE_SIZE}u;\n\
         const TILES_X: u32 = {tiles_x}u;\n\
         const TILES_Y: u32 = {tiles_y}u;\n\
         const RENDER_SCALE: f32 = {render_scale:?};\n\
         const TILE_COLD: u32 = {TILE_COLD}u;\n\
         const TILE_COPY: u32 = {TILE_COPY}u;\n\
         const TILE_ACTIVE: u32 = {TILE_ACTIVE}u;\n\
         const MAX_LAYERS: u32 = {MAX_LAYERS}u;\n\
         const LAYER_ORDER_VEC4S: u32 = {order}u;\n\
         const MIX_GLOBAL_VEC4S: u32 = {mix_global}u;\n\
         const MIX_PIGMENT_VEC4S: u32 = {mix_pigment}u;\n\
         const LIVE_PALETTE: u32 = {LIVE_PALETTE}u;\n\
         const MIX_DATA_VEC4S: u32 = {MIX_DATA_VEC4S}u;\n\
         const PIGMENT_MAX: f32 = {pigment_max:?};\n\
         const CROSS_RATIO: f32 = {cross:?};\n\
         const BRUSH_REF_RADIUS: f32 = {brush_ref:?};\n\
         const SAT_RATIO: f32 = {sat:?};\n\
         const CHORD_MAX: f32 = {chord:?};\n",
        render_scale = spec.render_scale(),
        order = MAX_LAYERS / 4,
        mix_global = mix::GLOBAL_VEC4S,
        mix_pigment = mix::PIGMENT_VEC4S,
        pigment_max = ::brush::load::PIGMENT_MAX,
        cross = params::CROSS_RATIO,
        brush_ref = params::BRUSH_REF_RADIUS,
        sat = params::SAT_RATIO,
        chord = params::CHORD_MAX,
    )
}
