// velocity.wgsl — 速度更新(浅水方程式の簡略版)と濡れ前線の拡張。書くのは水だけ。
// 水面(= 水深 + paper_amp × 紙ハイト)の勾配で加速し、減衰をかけ、vel_max で上限クランプする

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
@group(0) @binding(10) var pen_line_tex: texture_2d<f32>;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

// 薄い水膜は流れない(潤滑近似。薄膜の流量は厚さの3乗に比例して消える)。この水量以下で流れが止まりはじめる。
// 吸着の立ち上がり(transfer.wgsl の DEPOSIT_DRY_POINT=0.35)よりわずかに下にして「流れが止まる→定着」の順にする。
// 乾きかけの紙目駆動の流れが浮遊顔料を谷へ寄せ集めてざらつくのを防ぐ
const FLOW_MIN: f32 = 0.3;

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
    // 透水率 perm = 1 − line_block×ペン濃度。ペン線は水の境界になる
    var perm = 1.0;
    if (params.line_block > 0.0) {
        perm = clamp(1.0 - params.line_block * line_coverage(pen_line_tex, ip, dims), 0.0, 1.0);
    }

    // にじみ拡張: 乾いたセルは濡れた隣の水量に比例してマスク値を蓄積し、0.5 を超えたら濡れに昇格する。
    // 白い紙はサイジングで水をはじき、乾いた絵具の層(アラビアガム)は水を吸うので、
    // 拡張の速さを沈着顔料の量で変える(白い紙は wick_bare 倍)
    if (!is_wet(cell)) {
        var seep = 0.0;
        let n_l = load_clamped(src_water, ip + vec2i(-1, 0));
        let n_r = load_clamped(src_water, ip + vec2i(1, 0));
        let n_u = load_clamped(src_water, ip + vec2i(0, -1));
        let n_d = load_clamped(src_water, ip + vec2i(0, 1));
        seep += select(0.0, n_l.r, is_wet(n_l));
        seep += select(0.0, n_r.r, is_wet(n_r));
        seep += select(0.0, n_u.r, is_wet(n_u));
        seep += select(0.0, n_d.r, is_wet(n_d));
        // 谷(h=0)は最大2倍、山(h=1)はほぼ 0 倍で前線が進む
        let h = textureLoad(paper_tex, ip, 0).r;
        let seep_scale = mix(1.0, 2.0 * (1.0 - h), params.paper_wet);
        let dep_sum = dot(textureLoad(src_dep, ip, 0), vec4f(1.0));
        let wick = mix(params.wick_bare, 1.0, smoothstep(0.0, max(params.wick_ref, 1e-6), dep_sum));
        let mask = min(cell.a + params.wet_expand * params.dt * seep * seep_scale * perm * wick, 1.0);
        textureStore(dst_water, ip, vec4f(cell.r, 0.0, 0.0, mask));
        return;
    }

    // 乾いた隣接セルの水面は自セル値で代用(Neumann 境界)し、マスク境界へ向かう加速を消す
    let s_c = cell.r + params.paper_amp * textureLoad(paper_tex, ip, 0).r;
    let l = load_clamped(src_water, ip + vec2i(-1, 0));
    let r = load_clamped(src_water, ip + vec2i(1, 0));
    let u = load_clamped(src_water, ip + vec2i(0, -1));
    let d = load_clamped(src_water, ip + vec2i(0, 1));
    let h_l = load_clamped(paper_tex, ip + vec2i(-1, 0)).r;
    let h_r = load_clamped(paper_tex, ip + vec2i(1, 0)).r;
    let h_u = load_clamped(paper_tex, ip + vec2i(0, -1)).r;
    let h_d = load_clamped(paper_tex, ip + vec2i(0, 1)).r;
    let w_l = select(s_c, l.r + params.paper_amp * h_l, is_wet(l));
    let w_r = select(s_c, r.r + params.paper_amp * h_r, is_wet(r));
    let w_u = select(s_c, u.r + params.paper_amp * h_u, is_wet(u));
    let w_d = select(s_c, d.r + params.paper_amp * h_d, is_wet(d));
    let grad = vec2f(w_r - w_l, w_d - w_u) * 0.5;

    // damping は粘性の代用
    var vel = (cell.gb - params.accel * params.dt * grad) * (1.0 - params.damping);
    vel *= smoothstep(0.0, FLOW_MIN, cell.r);
    vel *= perm;

    // CFL 的制約: 1 ステップで vel_max セル以上動かさない
    let speed = length(vel);
    if (speed > params.vel_max) {
        vel *= params.vel_max / speed;
    }

    // 境界セルは速度ゼロ(水がキャンバス外へ逃げない)
    if (gid.x == 0u || gid.y == 0u || gid.x == dims.x - 1u || gid.y == dims.y - 1u) {
        vel = vec2f(0.0);
    }

    textureStore(dst_water, ip, vec4f(cell.r, vel, cell.a));
}
