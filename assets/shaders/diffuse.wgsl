// フィックの法則の陽解法。安定条件で1反復の係数は 0.2 までなので、速いにじみは反復回数で稼ぐ

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
// [i] = (密度 ρ, ステイニング ω, 粒状感 γ, 粒の細かさ μ)
@group(0) @binding(9) var<uniform> pigment: array<vec4f, 4>;
@group(0) @binding(10) var pen_line_tex: texture_2d<f32>;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;

fn edge_perm(here: f32, at: vec2i) -> f32 {
    if (params.line_block <= 0.0) {
        return 1.0;
    }
    let dims = textureDimensions(src_water);
    let there = line_coverage(pen_line_tex, clamp(at, vec2i(0), vec2i(dims) - 1), dims);
    return clamp(1.0 - params.line_block * max(here, there), 0.0, 1.0);
}

// 重み = (両セルの水量平均)^γ。水が引くと急に混ざらなくなり、乾きかけの縁の形が残る
const DIFFUSE_GAMMA: f32 = 4.0;

fn wet_weight(a: f32, b: f32) -> f32 {
    return pow(clamp(0.5 * (a + b), 0.0, 1.0), DIFFUSE_GAMMA);
}

// 顔料は φ の小さい方へ寄る。d = ½(φ_隣 − φ_自) は隣から見ると符号が反転するので、顔料の総量は保存される。
// ±DRIFT_MAX は陽解法の安定条件: 自セルの係数の合計が 4 近傍 × 0.2 × (1 + DRIFT_MAX) ≦ 1
const DRIFT_MAX: f32 = 0.25;

// 0°/90°/45°/135°。顔料ごとに組み合わせを変えないと、濃淡だけ揺れて混ぜた色の比率は揺れない
const MOTTLE_MIX: mat4x2f = mat4x2f(
    vec2f(1.0, 0.0),
    vec2f(0.0, 1.0),
    vec2f(0.70710677, 0.70710677),
    vec2f(0.70710677, -0.70710677),
);

fn potential(at: vec2i, gran: vec4f) -> vec4f {
    let p = load_clamped(paper_tex, at);
    let m = p.gb * MOTTLE_MIX;
    return params.paper_drift * gran * p.r + params.mix_mottle * m;
}

fn pigment_flux(w: f32, c_n: vec4f, c: vec4f, dphi: vec4f) -> vec4f {
    let d = clamp(0.5 * dphi, vec4f(-DRIFT_MAX), vec4f(DRIFT_MAX));
    return w * (c_n * (1.0 + d) - c * (1.0 - d));
}

// 重みが平均ではなく max^γ なのは、濡れ側の水が乾きかけ側へ吸い込まれる向きを殺さないため
const WATER_DIFFUSE: f32 = 0.15;
const WATER_GAMMA: f32 = 2.0;

fn cap_weight(a: f32, b: f32) -> f32 {
    return pow(clamp(max(a, b), 0.0, 1.0), WATER_GAMMA);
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
            textureStore(dst_susp, cp, textureLoad(src_susp, cp, 0));
        }
        return;
    }
    let ip = vec2i(gid.xy);
    let cell = textureLoad(src_water, ip, 0);
    let susp = textureLoad(src_susp, ip, 0);

    if (!is_wet(cell)) {
        textureStore(dst_water, ip, cell);
        textureStore(dst_susp, ip, susp);
        return;
    }

    // 乾いた隣は流束 0(Neumann 境界)。対になる流束が対称なので総量は保存される
    let n_l = load_clamped(src_water, ip + vec2i(-1, 0));
    let n_r = load_clamped(src_water, ip + vec2i(1, 0));
    let n_u = load_clamped(src_water, ip + vec2i(0, -1));
    let n_d = load_clamped(src_water, ip + vec2i(0, 1));
    var pen_c = 0.0;
    if (params.line_block > 0.0) {
        pen_c = line_coverage(pen_line_tex, ip, dims);
    }
    let gran = vec4f(pigment[0].z, pigment[1].z, pigment[2].z, pigment[3].z);
    let phi_c = potential(ip, gran);
    var flux = vec4f(0.0);
    var wflux = 0.0;
    if (is_wet(n_l)) {
        let perm = edge_perm(pen_c, ip + vec2i(-1, 0));
        flux += pigment_flux(wet_weight(cell.r, n_l.r) * perm,
            load_clamped(src_susp, ip + vec2i(-1, 0)), susp,
            potential(ip + vec2i(-1, 0), gran) - phi_c);
        wflux += cap_weight(cell.r, n_l.r) * perm * (n_l.r - cell.r);
    }
    if (is_wet(n_r)) {
        let perm = edge_perm(pen_c, ip + vec2i(1, 0));
        flux += pigment_flux(wet_weight(cell.r, n_r.r) * perm,
            load_clamped(src_susp, ip + vec2i(1, 0)), susp,
            potential(ip + vec2i(1, 0), gran) - phi_c);
        wflux += cap_weight(cell.r, n_r.r) * perm * (n_r.r - cell.r);
    }
    if (is_wet(n_u)) {
        let perm = edge_perm(pen_c, ip + vec2i(0, -1));
        flux += pigment_flux(wet_weight(cell.r, n_u.r) * perm,
            load_clamped(src_susp, ip + vec2i(0, -1)), susp,
            potential(ip + vec2i(0, -1), gran) - phi_c);
        wflux += cap_weight(cell.r, n_u.r) * perm * (n_u.r - cell.r);
    }
    if (is_wet(n_d)) {
        let perm = edge_perm(pen_c, ip + vec2i(0, 1));
        flux += pigment_flux(wet_weight(cell.r, n_d.r) * perm,
            load_clamped(src_susp, ip + vec2i(0, 1)), susp,
            potential(ip + vec2i(0, 1), gran) - phi_c);
        wflux += cap_weight(cell.r, n_d.r) * perm * (n_d.r - cell.r);
    }
    // 陽解法の安定条件で、係数はチャンネルごとに 0.2 に制限する
    let mob = vec4f(pigment[0].w, pigment[1].w, pigment[2].w, pigment[3].w);
    let k = clamp(vec4f(params.pigment_diffuse * params.dt) * mob, vec4f(0.0), vec4f(0.2));
    textureStore(dst_susp, ip, max(susp + k * flux, vec4f(0.0)));
    let kw = min(WATER_DIFFUSE * params.dt, 0.2);
    textureStore(dst_water, ip, vec4f(max(cell.r + kw * wflux, 0.0), cell.gb, cell.a));
}
