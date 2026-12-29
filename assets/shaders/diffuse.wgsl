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
    return pow(clamp(0.5 * (a + b) / (1.0 + max(params.damp_slow, 0.0)), 0.0, 1.0), DIFFUSE_GAMMA);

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

fn potential(p: vec4f, gran: vec4f) -> vec4f {
    let m = p.gb * MOTTLE_MIX;
    return params.paper_drift * gran * p.r + params.mix_mottle * m;
}

fn pigment_flux(w: vec4f, c_n: vec4f, c: vec4f, dphi: vec4f) -> vec4f {
    let d = clamp(0.5 * dphi, vec4f(-DRIFT_MAX), vec4f(DRIFT_MAX));
    return w * (c_n * (1.0 + d) - c * (1.0 - d));
}

// 紙の場所ごとの染み込みやすさ。隣り合う2セルで同じ値にしないと総量が保存されない
const PATH_CONTRAST: f32 = 5.0;
const PATH_MIN: f32 = 0.05;
const PATH_MAX: f32 = 2.2;

// 色が出会う所を探す距離。TILE_SIZE 以上にすると、計算していないタイルの古い値を読む
const MEET_REACH: i32 = 12;
const MEET_FULL: f32 = 0.03;

// 出会う色は片方が増えると片方が減る。水へ広がる色はどの顔料も同じ向きに減るので 0 になる
fn meeting(a: vec4f, b: vec4f) -> f32 {
    let gain = dot(max(b - a, vec4f(0.0)), vec4f(1.0));
    let loss = dot(max(a - b, vec4f(0.0)), vec4f(1.0));
    let total = dot(a + b, vec4f(1.0));
    return smoothstep(0.0, MEET_FULL, 2.0 * min(gain, loss) / (total + 0.01));
}

fn path_ease(here: vec4f, there: vec4f, ip: vec2i, step: vec2i) -> f32 {
    if (params.wet_paths <= 0.0) {
        return 1.0;
    }
    let behind = load_clamped(src_susp, ip - step * MEET_REACH);
    let ahead = load_clamped(src_susp, ip + step * (MEET_REACH + 1));
    let mottle = 0.5 * (here.g + there.g) - 0.5;
    let ease = clamp(exp(params.wet_paths * PATH_CONTRAST * mottle), PATH_MIN, PATH_MAX);
    return mix(1.0, ease, meeting(behind, ahead));
}

// 陽解法の安定条件で、1反復の係数の上限
const COEF_MAX: f32 = 0.2;

// 重みが平均ではなく max^γ なのは、濡れ側の水が乾きかけ側へ吸い込まれる向きを殺さないため
const WATER_DIFFUSE: f32 = 0.15;
const WATER_GAMMA: f32 = 2.0;

fn cap_weight(a: f32, b: f32) -> f32 {
    return pow(clamp(max(a, b), 0.0, 1.0), WATER_GAMMA);
}

// 水が減るほど、違う色が触れる所で、紙の通りやすい筋だけに色が染み込む。混ざって差が小さくなると止まる
const SEEP_DAMP: f32 = 0.5;
const SEEP_WET: f32 = 1.8;
const SEEP_GONE: f32 = 0.05;
const SEEP_ALIVE: f32 = 0.2;
const HUE_STOP: f32 = 0.15;
const HUE_FULL: f32 = 0.45;
const PAINT_FULL: f32 = 0.05;
const STEADY_NONE: f32 = 0.5;
const STEADY_FULL: f32 = 0.85;
const PATH_SHUT: f32 = 0.0;
const PATH_OPEN: f32 = 0.15;

// 下に敷かれた色は、上に置いた色の縁をまたいでもほとんど変わらない。水へ広がる色はどの顔料も一緒に減るので 0 になる
fn underlying_paint(a: vec4f, b: vec4f) -> f32 {
    let thin = min(a, b);
    let ratio = thin / max(max(a, b), vec4f(1e-5));
    return dot(thin * smoothstep(vec4f(STEADY_NONE), vec4f(STEADY_FULL), ratio), vec4f(1.0));
}

fn seep_weight(water: f32, mottle: f32, ip: vec2i, step: vec2i) -> f32 {
    let damp = (1.0 - smoothstep(SEEP_DAMP, SEEP_WET, water)) * smoothstep(SEEP_GONE, SEEP_ALIVE, water);
    let path = smoothstep(PATH_SHUT, PATH_OPEN, mottle);
    if (params.damp_seep <= 0.0 || damp * path <= 0.0) {
        return 0.0;
    }
    let a = load_clamped(src_susp, ip - step * MEET_REACH);
    let b = load_clamped(src_susp, ip + step * (MEET_REACH + 1));
    let ta = dot(a, vec4f(1.0));
    let tb = dot(b, vec4f(1.0));
    let hue_gap = 0.5 * dot(abs(a / max(ta, 1e-5) - b / max(tb, 1e-5)), vec4f(1.0));
    let touching = max(
        smoothstep(0.0, PAINT_FULL, underlying_paint(a, b)),
        meeting(a, b) * smoothstep(0.0, PAINT_FULL, min(ta, tb)),
    );
    return params.damp_seep * damp * path * smoothstep(HUE_STOP, HUE_FULL, hue_gap) * touching;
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
    let paper_c = load_clamped(paper_tex, ip);
    let gran = vec4f(pigment[0].z, pigment[1].z, pigment[2].z, pigment[3].z);
    let phi_c = potential(paper_c, gran);
    let mob = vec4f(pigment[0].w, pigment[1].w, pigment[2].w, pigment[3].w);
    let k = clamp(vec4f(params.pigment_diffuse * params.dt) * mob, vec4f(0.0), vec4f(COEF_MAX));
    let ease_max = COEF_MAX / max(k, vec4f(1e-6));
    let kw = min(WATER_DIFFUSE * params.dt, COEF_MAX);
    let water_ease_max = COEF_MAX / max(kw, 1e-6);
    let offsets = array<vec2i, 4>(vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1));
    let waters = array<vec4f, 4>(n_l, n_r, n_u, n_d);
    var flux = vec4f(0.0);
    var wflux = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let n = waters[i];
        if (!is_wet(n)) {
            continue;
        }
        let at = ip + offsets[i];
        let perm = edge_perm(pen_c, at);
        let paper_n = load_clamped(paper_tex, at);
        let ease = path_ease(paper_c, paper_n, ip, offsets[i]);
        let seep = seep_weight(0.5 * (cell.r + n.r), 0.5 * (paper_c.g + paper_n.g) - 0.5, ip, offsets[i]);
        flux += pigment_flux(min(wet_weight(cell.r, n.r) + seep, 1.0) * perm * min(vec4f(ease), ease_max),
            load_clamped(src_susp, at), susp, potential(paper_n, gran) - phi_c);
        wflux += cap_weight(cell.r, n.r) * perm * min(ease, water_ease_max) * (n.r - cell.r);
    }
    textureStore(dst_susp, ip, max(susp + k * flux, vec4f(0.0)));
    textureStore(dst_water, ip, vec4f(max(cell.r + kw * wflux, 0.0), cell.gb, cell.a));
}
