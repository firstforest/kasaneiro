// 3×3 の膨張で足りるのは vel_max × sim_steps < TILE_SIZE の範囲。
// このパスは水・浮遊・沈着の3枚とも書くパス(splat / transfer)が走るフレームにだけ走らせる(dirty の前提)

@group(0) @binding(0) var<storage, read> raw_active: array<u32>;
@group(0) @binding(1) var<storage, read_write> active_out: array<u32>;
// common.wgsl の pressure_curve が参照するため束ねる
@group(0) @binding(2) var<uniform> params: SimParams;
@group(0) @binding(3) var<storage, read_write> dirty: array<u32>;
@group(0) @binding(4) var paper_tex: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let tiles = tile_counts(textureDimensions(paper_tex));
    if (gid.x >= tiles.x || gid.y >= tiles.y) {
        return;
    }
    var a = 0u;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let nx = i32(gid.x) + dx;
            let ny = i32(gid.y) + dy;
            if (nx < 0 || ny < 0 || nx >= i32(tiles.x) || ny >= i32(tiles.y)) {
                continue;
            }
            if (raw_active[u32(ny) * tiles.x + u32(nx)] != 0u) {
                a = 1u;
            }
        }
    }
    let idx = gid.y * tiles.x + gid.x;
    if (a != 0u) {
        active_out[idx] = TILE_ACTIVE;
    } else if (dirty[idx] != 0u) {
        active_out[idx] = TILE_COPY;
    } else {
        active_out[idx] = TILE_COLD;
    }
    dirty[idx] = a;
}
