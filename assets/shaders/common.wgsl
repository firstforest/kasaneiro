// 水 = (水量, 速度x, 速度y, 濡れマスク 0|1)、浮遊・沈着顔料 = パレットの4スロット、紙ハイト 0 = 谷 / 1 = 山。
// 書くテクスチャは TILE_ACTIVE と TILE_COPY のタイルの全テクセルを書く(TILE_COLD は2枚が一致しているので書かない)。
// どのパスがどれを書くかは crates/gpu/src/lib.rs の COMPUTE_SHADERS と揃える

// crates/params/src/lib.rs の SimParams と同レイアウト(tests/sim_params_layout.rs が検査)
struct SimParams {
    brush_radius: f32,
    brush_water: f32,
    brush_velocity: f32,
    dt: f32,
    accel: f32,
    damping: f32,
    xi: f32,
    relax_iters: u32,
    vel_max: f32,
    display_mode: u32,
    display_gain: f32,
    wet_expand: f32,
    brush_pigment: f32,
    deposit_rate: f32,
    lift_rate: f32,
    evap_rate: f32,
    pigment_diffuse: f32,
    diffuse_iters: u32,
    brush_channel: u32,
    pigment_density: f32,
    paper_amp: f32,
    paper_gran: f32,
    paper_wet: f32,
    edge_eta: f32,
    edge_radius: u32,
    pressure_radius: f32,
    pressure_water: f32,
    pressure_pigment: f32,
    pressure_gamma: f32,
    dry_shift: f32,
    dry_gran: f32,
    dry_edge: f32,
    rewet_water: f32,
    tool: u32,           // 0=描画 / 1=リフト(削り) / 2=消去 / 3=吸い取り
    lift_strength: f32,
    compose_mode: u32,   // 0=multiply / 1=KM
    line_mode: u32,        // 0=鉛筆 / 1=ペン / 2=ハイライト
    line_eraser: u32,      // 0=描画 / 1=減算
    pencil_radius: f32,
    pencil_strength: f32,
    pencil_gran: f32,
    pen_radius: f32,
    pen_strength: f32,
    show_pencil: u32,
    show_pen: u32,
    line_block: f32,
    highlight_radius: f32,
    highlight_strength: f32,
    show_highlight: u32,
    active_tiles: u32,
    paint_pickup: f32,
    brush_exchange: f32,
    absorb_rate: f32,
    brush_hold: f32,
    lift_blot: f32,
    brush_tip: f32,
    brush_refill_time: f32,
    paper_drift: f32,
    mix_mottle: f32,
    advect_sharp: f32,
    wick_bare: f32,
    wick_ref: f32,
    edge_aa: f32,
    pen_smooth: f32,
    pencil_eraser_radius: f32,
    pen_eraser_radius: f32,
    highlight_eraser_radius: f32,
    pen_smooth_speed: f32,
    pen_tail: f32,
    brush_contact: f32,
    brush_size_hold: f32,
    wet_paths: f32,
    pencil_red: f32,
    pencil_green: f32,
    pencil_blue: f32,
    pencil_opacity: f32,
    flood_level: f32,
    damp_slow: f32,
    damp_seep: f32,
};

fn tile_counts(sim_size: vec2u) -> vec2u {
    return sim_size / TILE_SIZE;
}

fn tile_index_of(p: vec2u, sim_size: vec2u) -> u32 {
    return (p.y / TILE_SIZE) * tile_counts(sim_size).x + (p.x / TILE_SIZE);
}

fn render_scale(render_size: vec2u, sim_size: vec2u) -> f32 {
    return f32(render_size.x) / f32(sim_size.x);
}

// 比が整数でなければ、足跡の端の画素は重なった割合だけ効く
fn line_coverage(t: texture_2d<f32>, ip: vec2i, sim_size: vec2u) -> f32 {
    let render_size = textureDimensions(t);
    let scale = render_scale(render_size, sim_size);
    let lo = vec2f(ip) * scale;
    let hi = lo + vec2f(scale);
    let i0 = vec2i(floor(lo));
    let i1 = vec2i(ceil(hi)) - 1;
    let last = vec2i(render_size) - 1;
    var sum = 0.0;
    for (var y = i0.y; y <= i1.y; y++) {
        let wy = min(hi.y, f32(y + 1)) - max(lo.y, f32(y));
        for (var x = i0.x; x <= i1.x; x++) {
            let wx = min(hi.x, f32(x + 1)) - max(lo.x, f32(x));
            sum += wx * wy * textureLoad(t, clamp(vec2i(x, y), vec2i(0), last), 0).r;
        }
    }
    return sum / (scale * scale);
}

fn pressure_curve(pressure: f32) -> f32 {
    return pow(clamp(pressure, 0.0, 1.0), max(params.pressure_gamma, 0.01));
}

// crates/brush/src/splat.rs の Splat と同レイアウト(32 バイト)
struct Splat {
    pos: vec2f,
    vel: vec2f,
    pressure: f32,
    feed: f32,
    scale: f32,
    chunk: f32,
};

struct SplatBuffer {
    count: u32,
    fluid_count: u32,
    brush_dt: f32,
    line_origin: u32,  // 線画パスの dispatch 原点(8×8 workgroup 単位。下位 16bit = x / 上位 16bit = y)
    splats: array<Splat>,
};

// crates/gpu-wire/src/lib.rs の BrushState と同レイアウト(64 バイト)。水 1 = その室が満タン、顔料 1 = 標準の1回分
struct Brush {
    tip_water: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    tip_pigment: vec4f,
    belly_water: f32,
    _pad3: f32,
    _pad4: f32,
    _pad5: f32,
    belly_pigment: vec4f,
};

// WGSL に float の atomic が無いので固定小数点(水 × FLOW_SCALE、顔料は筆の回数分に直して × FLOW_DOSE_SCALE)の i32 で足す。穂先へ入った向きが正
struct BrushFlow {
    amount: array<atomic<i32>, 5>,
};

// 1セル1フレームの受け渡しは満タン水位(2 前後)までなので、
// 既定の水量ならいちばん太い筆でも i32 に収まる
const FLOW_SCALE: f32 = 4096.0;
// 回数分は満タン水位 × PIGMENT_MAX まで動くので、水より粗くする。brush_pigment を変えても余裕は変わらない
const FLOW_DOSE_SCALE: f32 = 300.0;

// 満タンの室の標準の1回分が、紙の上で濃さ brush_pigment ÷ brush_water になる単位
fn pigment_per_dose_water(brush_pigment: f32, brush_water: f32) -> f32 {
    return max(brush_pigment, 1e-6) / brush_water;
}

// 乾いた紙との境界はキャンバス端と同じ「壁」として扱う
fn is_wet(cell: vec4f) -> bool {
    return cell.a > 0.5;
}

fn load_clamped(t: texture_2d<f32>, p: vec2i) -> vec4f {
    let dims = vec2i(textureDimensions(t));
    return textureLoad(t, clamp(p, vec2i(0), dims - 1), 0);
}

// rgba32float はサンプラーでフィルタできないので手動で補間する
fn load_bilinear(t: texture_2d<f32>, p: vec2f) -> vec4f {
    let q = p - 0.5;
    let base = floor(q);
    let f = q - base;
    let i = vec2i(base);
    let c00 = load_clamped(t, i);
    let c10 = load_clamped(t, i + vec2i(1, 0));
    let c01 = load_clamped(t, i + vec2i(0, 1));
    let c11 = load_clamped(t, i + vec2i(1, 1));
    return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
}

// 「色がある/ない」を3×3テントでならした場 B とその Sobel 勾配から、縁(B=0.5)までの符号つき距離を出す。
// 色のあるテクセルは覆う割合で薄め、色のないテクセルは隣の濃さをその割合だけ借りる。c_in は行優先
const EDGE_AA_PRESENCE: f32 = 0.002; // density×総濃度(≒被覆率)がこれを超えるテクセルを「色がある」とする
fn edge_aa_conc(c_in: array<vec4f, 9>, density: f32, strength: f32) -> vec4f {
    var c = c_in;
    let center = max(c[4], vec4f(0.0));
    if (strength <= 0.0) {
        return center;
    }
    var pres: array<f32, 9>;
    for (var i = 0u; i < 9u; i++) {
        c[i] = max(c[i], vec4f(0.0));
        pres[i] = select(0.0, 1.0, density * dot(c[i], vec4f(1.0)) > EDGE_AA_PRESENCE);
    }
    let b = (pres[0] + pres[2] + pres[6] + pres[8]
        + 2.0 * (pres[1] + pres[3] + pres[5] + pres[7]) + 4.0 * pres[4]) / 16.0;
    let gx = (pres[2] + 2.0 * pres[5] + pres[8] - pres[0] - 2.0 * pres[3] - pres[6]) / 8.0;
    let gy = (pres[6] + 2.0 * pres[7] + pres[8] - pres[0] - 2.0 * pres[1] - pres[2]) / 8.0;
    let g = length(vec2f(gx, gy));
    if (g < 1e-4) {
        return center;
    }
    let cov = clamp((b - 0.5) / g + 0.5, 0.0, 1.0);
    if (pres[4] > 0.5) {
        return center * mix(1.0, cov, strength);
    }
    var w = array<f32, 9>(1.0, 2.0, 1.0, 2.0, 0.0, 2.0, 1.0, 2.0, 1.0);
    var sum = vec4f(0.0);
    var wsum = 0.0;
    for (var i = 0u; i < 9u; i++) {
        sum += (w[i] * pres[i]) * c[i];
        wsum += w[i] * pres[i];
    }
    if (wsum <= 0.0) {
        return center;
    }
    return center + (sum / wsum - center) * (cov * strength);
}
