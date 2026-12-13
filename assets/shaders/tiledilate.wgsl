// tiledilate.wgsl — アクティブタイルの第2段: raw_active を3×3で膨張させて active を作る(1 invocation = 1タイル)。
// 濡れ前線の外側タイルを先に有効化しておくので、vel_max × sim_steps < TILE_SIZE の範囲で前線が凍りつかない。
//
// dirty: 計算したタイルはそのフレームの最後で ping-pong の2枚が食い違うので dirty=1 を残し、
// 次に計算しなければ TILE_COPY にする。COPY のタイルは各パスが自分の書くテクスチャをコピーするので、
// 3枚とも書くパス(splat / transfer)を通った時点で揃う。このパスはそのどちらかが走るフレームにだけ走るので、
// 「今フレーム計算するタイル」がそのまま次の dirty になる

@group(0) @binding(0) var<storage, read> raw_active: array<u32>;
@group(0) @binding(1) var<storage, read_write> active_out: array<u32>;
// common.wgsl の pressure_curve が参照するため束ねる(このパスでは使わない)
@group(0) @binding(2) var<uniform> params: SimParams;
@group(0) @binding(3) var<storage, read_write> dirty: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= TILES_X || gid.y >= TILES_Y) {
        return;
    }
    var a = 0u;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let nx = i32(gid.x) + dx;
            let ny = i32(gid.y) + dy;
            if (nx < 0 || ny < 0 || nx >= i32(TILES_X) || ny >= i32(TILES_Y)) {
                continue;
            }
            if (raw_active[u32(ny) * TILES_X + u32(nx)] != 0u) {
                a = 1u;
            }
        }
    }
    let idx = gid.y * TILES_X + gid.x;
    if (a != 0u) {
        active_out[idx] = TILE_ACTIVE;
    } else if (dirty[idx] != 0u) {
        active_out[idx] = TILE_COPY;
    } else {
        active_out[idx] = TILE_COLD;
    }
    dirty[idx] = a;
}
