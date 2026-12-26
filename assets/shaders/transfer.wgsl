// transfer.wgsl — 浮遊顔料 ⇄ 沈着顔料の交換(Curtis 1997 の TransferPigment 簡略版)と水の蒸発。
// 吸着/脱着率を紙ハイトと顔料個性(binding 9)で変調する

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(5) var dst_dep: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
// [i] = (密度 ρ, ステイニング ω, 粒状感 γ, 粒の細かさ μ)
@group(0) @binding(9) var<uniform> pigment: array<vec4f, 4>;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

// 吸着の水依存カーブ: 水膜が保たれている間(w ≥ DEPOSIT_DRY_POINT)は DEPOSIT_WET_FLOOR に張り付き、
// 膜が切れると 2.0 へ立ち上がる(沈着はウォッシュの流れが止まってから始まる)。
// 水量に比例して滑らかに減るカーブだと、毛細管拡散が水を薄く延ばす途中で吸着が効き、色が移動の途中で固まる。
// 濡れている間の沈着は毎秒約14%(ρ=1)まで抑える
const DEPOSIT_WET_FLOOR: f32 = 0.1; // 水膜がある間の吸着倍率(0 にすると濡れている間は全く沈まない)
const DEPOSIT_DRY_POINT: f32 = 0.35; // 吸着が立ち上がる水量しきい値(上げるほど早く沈み始める)

fn deposit_weight(w: f32) -> f32 {
    return mix(2.0, DEPOSIT_WET_FLOOR, smoothstep(0.0, DEPOSIT_DRY_POINT, w));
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
            textureStore(dst_susp, cp, textureLoad(src_susp, cp, 0));
            textureStore(dst_dep, cp, textureLoad(src_dep, cp, 0));
        }
        return;
    }
    let ip = vec2i(gid.xy);
    let cell = textureLoad(src_water, ip, 0);
    let susp = textureLoad(src_susp, ip, 0);
    let dep = textureLoad(src_dep, ip, 0);

    if (!is_wet(cell)) {
        textureStore(dst_water, ip, cell);
        textureStore(dst_susp, ip, susp);
        textureStore(dst_dep, ip, dep);
        return;
    }

    let w = clamp(cell.r, 0.0, 1.0);
    let h = textureLoad(paper_tex, ip, 0).r;

    var down = vec4f(0.0);
    var up = vec4f(0.0);
    for (var c = 0u; c < 4u; c++) {
        let rho = pigment[c].x;
        let omega = pigment[c].y;
        let gamma = pigment[c].z;
        // 凹部(h=0)で強め・凸部(h=1)で弱め、効き幅は γ に比例
        let gran = max(1.0 + params.paper_gran * gamma * (1.0 - 2.0 * h), 0.0);
        let down_rate = clamp(params.deposit_rate * rho * params.dt * deposit_weight(w) * gran, 0.0, 1.0);
        // ステイニング顔料は (1−ω) で残る
        let up_rate = clamp(params.lift_rate * params.dt * w * (1.0 - omega), 0.0, 1.0);
        down[c] = susp[c] * down_rate;
        up[c] = dep[c] * up_rate;
    }

    // 蒸発しても濡れマスクは残す
    let water = max(cell.r - params.evap_rate * params.dt, 0.0);

    textureStore(dst_water, ip, vec4f(water, cell.gb, cell.a));
    textureStore(dst_susp, ip, max(susp - down + up, vec4f(0.0)));
    textureStore(dst_dep, ip, max(dep + down - up, vec4f(0.0)));
}
