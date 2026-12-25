// common.wgsl — 全シェーダー共通の定義。Rust 側(gpu/mod.rs)が各 .wgsl の先頭に連結する。
//
// シミュレーションテクスチャ(rgba32float、ping-pong 2枚組):
//   水:       r = 水量 / g = 速度x / b = 速度y / a = 濡れマスク(0=乾いた紙 / 1=濡れた領域)
//   浮遊顔料: rgba = パレットの4スロット(移流する)
//   沈着顔料: 同上(紙に定着した分。移流しない)
// 紙ハイト: r32float 1枚、0=谷 / 1=山。ping-pong しない
// compute パスの binding は全シェーダー共通:
//   0/1 = 水 src/dst, 2/3 = 浮遊 src/dst, 4/5 = 沈着 src/dst, 6 = params, 7 = splats, 8 = 紙ハイト
//   9 = 顔料個性 array<vec4f, 4>、各 vec4 = (密度 ρ, ステイニング ω, 粒状感 γ, 粒の細かさ μ)
//   10 = 清書ペンの線画(r32float、レンダ格子)。シミュのテクセルからは line_coverage で読む
//   11 = アクティブタイルの状態
//   12 = 塗る筆の中身(Brush、read_write)
//   13 = 穂先と紙が受け渡した量の集計(BrushFlow、atomic)
// ping-pong の反転はテクスチャごと。パスは自分が変えるテクスチャだけを dst に書き、Rust 側がその分だけ反転する
// (crates/gpu/src/lib.rs の COMPUTE_SHADERS が正典。シェーダーの textureStore と揃える)。
// 書くテクスチャは TILE_ACTIVE と TILE_COPY のタイルの全テクセルを書くこと。
// TILE_COLD のタイルは2枚が一致しているので書かない
// 乾燥レイヤー: rgba32float の texture array(1 スライス = 1 乾燥レイヤー)。bake.wgsl だけが binding 9 に書く

// crates/params/src/lib.rs の SimParams と同レイアウトにすること(tests/sim_params_layout.rs が検査)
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
    pen_smooth: f32,        // CPU 側で使う。シェーダーは読まない
    pencil_eraser_radius: f32,
    pen_eraser_radius: f32,
    highlight_eraser_radius: f32,
    pen_smooth_speed: f32,  // CPU 側で使う
    pen_tail: f32,          // CPU 側で使う
    brush_contact: f32,
    brush_size_hold: f32,
};

// アクティブタイル: tilescan + tiledilate がタイルの状態(binding 11。TILE_COLD / TILE_COPY / TILE_ACTIVE)を作る。
// 各シミュパスは ACTIVE だけ計算し、COPY は自分が書くテクスチャを素通しでコピー、COLD は何も書かない。
// TILE_SIZE など Rust と共有する定数は crates/gpu/src/prelude.rs の shader_prelude が生成し、このファイルの前に連結する。
// キャンバスの寸法は定数にせず、束ねたテクスチャの textureDimensions から求める
// (寸法の違うキャンバスが同じパイプラインを使い回せるように)

// sim = シミュ格子の寸法
fn tile_counts(sim: vec2u) -> vec2u {
    return sim / TILE_SIZE;
}

fn tile_index_of(p: vec2u, sim: vec2u) -> u32 {
    return (p.y / TILE_SIZE) * tile_counts(sim).x + (p.x / TILE_SIZE);
}

// レンダ格子 ÷ シミュ格子(crates/canvas の CanvasSpec::render_scale と同じ。縦横で共通)
fn render_scale(render: vec2u, sim: vec2u) -> f32 {
    return f32(render.x) / f32(sim.x);
}

// レンダ格子の線画テクスチャ t を、シミュのテクセル ip の足跡 [ip, ip+1) × render_scale で面積平均した値。
// 比が整数でなければ足跡の端の画素は重なった割合だけ効く
fn line_coverage(t: texture_2d<f32>, ip: vec2i, sim: vec2u) -> f32 {
    let render = textureDimensions(t);
    let scale = render_scale(render, sim);
    let lo = vec2f(ip) * scale;
    let hi = lo + vec2f(scale);
    let i0 = vec2i(floor(lo));
    let i1 = vec2i(ceil(hi)) - 1;
    let last = vec2i(render) - 1;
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

// 実効値 = 基準値 × mix(1, pressure_curve(筆圧), 効き)。マウス(筆圧 1.0)は常に 1
fn pressure_curve(pressure: f32) -> f32 {
    return pow(clamp(pressure, 0.0, 1.0), max(params.pressure_gamma, 0.01));
}

// crates/brush/src/splat.rs の Splat と同レイアウト(32 バイト)
struct Splat {
    pos: vec2f,      // テクセル座標
    vel: vec2f,      // ストローク方向の単位ベクトル
    pressure: f32,
    feed: f32,       // 1 = 塗る筆を置いたまま動かない間に毎フレーム積む splat
    scale: f32,      // 穂先の中身のうち、この splat の時点で残っている割合の予測(乾いた紙・補充なしの場合)
    chunk: f32,      // 受け渡しの塊の頭の印(CPU 側だけが読む)
};

struct SplatBuffer {
    count: u32,
    fluid_count: u32,  // 流体へ流す splat 数(線画ツールのフレームは 0)
    brush_dt: f32,     // 前回の brush パスからの経過秒
    line_origin: u32,  // 線画パスの dispatch 原点(8×8 workgroup 単位。下位 16bit = x / 上位 16bit = y)
    splats: array<Splat>,
};

// crates/gpu-wire/src/lib.rs の BrushState と同レイアウト(64 バイト)。
// 水 1 = その室が満タン、顔料 1 = 標準の1回分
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

// 1フレーム分、穂先へ入った向きが正。WGSL に float の atomic が無いので固定小数点(× FLOW_SCALE)の i32 で足す。
// [0] = 水、[1..4] = 4スロットの顔料
struct BrushFlow {
    amount: array<atomic<i32>, 5>,
};

// 1セル1フレームの受け渡しは満タン水位(2 前後)までなので、
// 64px の筆で 1024² のキャンバスを1フレームで横切っても i32 に収まる
const FLOW_SCALE: f32 = 4096.0;

// 水が動くのは濡れたセルだけ。乾いた紙との境界はキャンバス端と同じ「壁」として扱う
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

// 縁のアンチエイリアス: 「色がある/ない」を3×3テントでならした場 B と、その勾配(Sobel)から縁(B=0.5)までの
// 符号つき距離を出し、テクセルを覆う割合 cov = clamp(距離 + 0.5, 0, 1) にする。色のあるテクセルは cov で
// 薄め、色のないテクセルは隣の色のあるテクセルの濃さを cov だけ借りる。グリッドに沿った真っ直ぐな縁は
// cov が 1 / 0 になるので変わらない。
// c[(dy+1)*3 + (dx+1)] = 近傍テクセルの顔料濃度(浮遊+沈着)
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
