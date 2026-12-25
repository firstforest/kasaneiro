// flowout.wgsl — Curtis 1997 のエッジダークニング(FlowOutward)。書くのは水だけ。
// 濡れマスク M のボックスぼかし M'(半径 edge_radius)を使い、縁に近いセルほど水を除去する:
//   p ← p − η·(1−M')·M
// 縁で水が減ると水面勾配が縁向きになり、次の速度更新・移流が浮遊顔料を縁へ運んで溜める。
// edge_eta = 0 のときは CPU 側がこのパスの dispatch 自体を省略する

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(src_water);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    // COPY のタイルは書くテクスチャを素通しで揃え、COLD は何も書かない
    let tile = tile_active[tile_index_of(gid.xy, dims)];
    if (tile != TILE_ACTIVE) {
        if (tile == TILE_COPY) {
            let cp = vec2i(gid.xy);
            textureStore(dst_water, cp, textureLoad(src_water, cp, 0));
        }
        return;
    }
    let ip = vec2i(gid.xy);
    let cell = textureLoad(src_water, ip, 0);

    if (!is_wet(cell)) {
        textureStore(dst_water, ip, cell);
        return;
    }

    let radius = i32(clamp(params.edge_radius, 1u, 8u));
    var sum = 0.0;
    for (var dy = -radius; dy <= radius; dy++) {
        for (var dx = -radius; dx <= radius; dx++) {
            let n = load_clamped(src_water, ip + vec2i(dx, dy));
            sum += select(0.0, 1.0, is_wet(n));
        }
    }
    let side = f32(2 * radius + 1);
    let m_blur = sum / (side * side);

    let water = max(cell.r - params.edge_eta * params.dt * (1.0 - m_blur), 0.0);
    textureStore(dst_water, ip, vec4f(water, cell.gb, cell.a));
}
