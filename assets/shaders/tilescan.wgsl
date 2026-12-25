// tilescan.wgsl — アクティブタイルの第1段: タイルごとの生の有効フラグ raw_active を作る(1 invocation = 1タイル)。
// シミュ本体より前に current テクスチャを src として読む。active_tiles==0 のときは全タイル有効

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: SimParams;
@group(0) @binding(4) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(5) var<storage, read_write> raw_active: array<u32>;

// これ以下の浮遊顔料濃度は表示にも沈着量にも見えない
const SUSP_EPS: f32 = 1e-6;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let tiles = tile_counts(textureDimensions(src_water));
    if (gid.x >= tiles.x || gid.y >= tiles.y) {
        return;
    }
    let idx = gid.y * tiles.x + gid.x;

    if (params.active_tiles == 0u) {
        raw_active[idx] = 1u;
        return;
    }

    let x0 = gid.x * TILE_SIZE;
    let y0 = gid.y * TILE_SIZE;

    // 濡れマスクが立ち、水・速度・浮遊顔料のどれかが残るセルがあれば有効。
    // - 乾いたセルは全パスが素通しにするので、沈着顔料が載っていても計算不要
    // - 水・速度・浮遊がすべて 0 の濡れセルは全パスの不動点になる(速度は水 0 の次のステップで 0 に落ちる)
    // - 隣から水が入るセル・育ちかけのマスクは水の残るセルの隣にしか生じず、tiledilate の膨張に含まれる
    // 浮遊顔料は沈着で指数的に減って厳密な 0 になりにくいので、SUSP_EPS 以下は止めてよい
    var flag = 0u;
    for (var dy = 0u; dy < TILE_SIZE; dy++) {
        for (var dx = 0u; dx < TILE_SIZE; dx++) {
            let ip = vec2i(i32(x0 + dx), i32(y0 + dy));
            let cell = textureLoad(src_water, ip, 0);
            if (!is_wet(cell)) {
                continue;
            }
            let susp = textureLoad(src_susp, ip, 0);
            if (any(cell.rgb != vec3f(0.0)) || any(susp > vec4f(SUSP_EPS))) {
                flag = 1u;
            }
        }
    }

    // ブラシが触れるタイルも有効化。タイル中心とのチェビシェフ距離 < ブラシ半径 + 1タイル(安全側)。
    // 筆圧で実効半径は brush_radius 以下なので取りこぼさない
    if (flag == 0u) {
        let cx = f32(x0) + f32(TILE_SIZE) * 0.5;
        let cy = f32(y0) + f32(TILE_SIZE) * 0.5;
        let reach = params.brush_radius + f32(TILE_SIZE);
        for (var i = 0u; i < splat_buf.fluid_count; i++) {
            let sp = splat_buf.splats[i].pos;
            if (abs(sp.x - cx) < reach && abs(sp.y - cy) < reach) {
                flag = 1u;
                break;
            }
        }
    }

    raw_active[idx] = flag;
}
