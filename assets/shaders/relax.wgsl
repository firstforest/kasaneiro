// relax.wgsl — 発散の反復緩和パス(M1a)。Curtis 1997 の RelaxDivergence: δ = −ξ·div。
// 1 dispatch = 1 反復。CPU 側(gpu/callback.rs の encode_frame)が relax_iters 回 ping-pong で呼ぶ。
// 元論文はスタガード格子でセルの δ を周囲の速度に散布(scatter)するが、
// GPU では gather 形式に書き換える: 各セルが左右上下の δ を集めて自分の速度を直す。
// 書くのは水テクスチャだけ(顔料テクスチャは dst に書かず、反転もしない)。
// 先頭に common.wgsl が連結される。

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
// アクティブタイル(M6): タイルの状態(TILE_COLD / TILE_COPY / TILE_ACTIVE。tiledilate.wgsl 参照)
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

// セル(値 c)の δ。l / r / u / d はそのセルの左右上下の値。発散は中心差分。
// 乾いたセルは緩和に参加しない(δ=0)。マスク境界は壁として振る舞う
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
    // アクティブタイル: 計算しないタイルは、2枚が食い違いうる(COPY)ときだけこのパスが書くテクスチャを
    // 素通しでコピーして揃え、一致している(COLD)ときは何も書かずに return
    let tile = tile_active[tile_index_of(gid.xy)];
    if (tile != TILE_ACTIVE) {
        if (tile == TILE_COPY) {
            let cp = vec2i(gid.xy);
            textureStore(dst_water, cp, textureLoad(src_water, cp, 0));
        }
        return;
    }
    let ip = vec2i(gid.xy);
    let cell = textureLoad(src_water, ip, 0);

    // 乾いたセルは素通し(wet-area mask)
    if (!is_wet(cell)) {
        textureStore(dst_water, ip, cell);
        return;
    }

    // 自セルと左右上下の δ に要るのは距離 2 までの菱形の 13 テクセル。隣の δ ごとに読み直すと
    // 同じテクセルを何度も読むので、先に1回ずつ読む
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

    // 水量: 発散している(流出超過の)セルから水を減らし、収束セルに足す(非負クランプ)
    let water = max(cell.r + delta(cell, l, r, u, d), 0.0);

    // 速度: 隣接セルの δ を圧力のように受けて発散を打ち消す方向へ補正
    let vx = cell.g + 0.5 * (delta(l, ll, cell, lu, ld) - delta(r, cell, rr, ru, rd));
    let vy = cell.b + 0.5 * (delta(u, lu, ru, uu, cell) - delta(d, ld, rd, cell, dd));

    textureStore(dst_water, ip, vec4f(water, vx, vy, cell.a));
}
