// Curtis 1997 の RelaxDivergence: δ = −ξ·div。論文は δ を周囲へ scatter するが、GPU では周囲の δ を gather する

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

// 乾いたセルは δ=0(マスク境界は壁)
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

    let vx = cell.g + 0.5 * (delta(l, ll, cell, lu, ld) - delta(r, cell, rr, ru, rd));
    let vy = cell.b + 0.5 * (delta(u, lu, ru, uu, cell) - delta(d, ld, rd, cell, dd));

    textureStore(dst_water, ip, vec4f(water, vx, vy, cell.a));
}
