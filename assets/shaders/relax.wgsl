// relax.wgsl — 発散の反復緩和(Curtis 1997 の RelaxDivergence: δ = −ξ·div)。書くのは水だけ。
// 1 dispatch = 1 反復で、CPU 側が relax_iters 回 ping-pong で呼ぶ。
// 元論文はセルの δ を周囲の速度に scatter するが、GPU では各セルが左右上下の δ を gather して自分の速度を直す

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

// l / r / u / d はセル c の左右上下。発散は中心差分。乾いたセルは δ=0(マスク境界は壁)
fn delta(c: vec4f, l: vec4f, r: vec4f, u: vec4f, d: vec4f) -> f32 {
    if (!is_wet(c)) {
        return 0.0;
    }
    return -params.xi * (0.5 * ((r.g - l.g) + (d.b - u.b)));
}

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

    // 自セルと左右上下の δ に要る距離 2 までの菱形 13 テクセルを1回ずつ読む
    let l = load_clamped(src_water, ip + vec2i(-1, 0));
    let r = load_clamped(src_water, ip + vec2i(1, 0));
    let u = load_clamped(src_water, ip + vec2i(0, -1));
    let d = load_clamped(src_water, ip + vec2i(0, 1));
    let ll = load_clamped(src_water, ip + vec2i(-2, 0));
    let rr = load_clamped(src_water, ip + vec2i(2, 0));
    let uu = load_clamped(src_water, ip + vec2i(0, -2));
    let dd = load_clamped(src_water, ip + vec2i(0, 2));
    let lu = load_clamped(src_water, ip + vec2i(-1, -1));
    let ru = load_clamped(src_water, ip + vec2i(1, -1));
    let ld = load_clamped(src_water, ip + vec2i(-1, 1));
    let rd = load_clamped(src_water, ip + vec2i(1, 1));

    let water = max(cell.r + delta(cell, l, r, u, d), 0.0);

    // 隣接セルの δ を圧力のように受けて発散を打ち消す
    let vx = cell.g + 0.5 * (delta(l, ll, cell, lu, ld) - delta(r, cell, rr, ru, rd));
    let vy = cell.b + 0.5 * (delta(u, lu, ru, uu, cell) - delta(d, ld, rd, cell, dd));

    textureStore(dst_water, ip, vec4f(water, vx, vy, cell.a));
}
