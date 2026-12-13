// display.wgsl — シミュレーションテクスチャを egui のキャンバス領域に表示する。
// params.display_mode:
//   0 = 通常 / 1 = 水量 / 2 = 速度場(色相=方向、明度=大きさ)/ 3 = 湿りオーバーレイ /
//   4 = 浮遊顔料 / 5 = 沈着顔料 / 6 = 紙ハイト / 7 = アクティブタイル
//
// 層「内」の混色は mixbox の latent 空間での線形混合(render_conc)。latent は CPU 側が計算して uniform で渡す。
// 層「間」の合成は params.compose_mode:
//   0 = multiply: 湿レイヤーの紙上発色 × Π(可視な乾燥レイヤーを白地に置いた透過率)
//   1 = KM: 各層を白地/黒地に置いた発色 R_w,R_b から R=R_b・T²=(R_w−R_b)(1−R_b) を導き
//       (crates/km/src/lib.rs の簡約)、紙を最下層に光学合成する。リニア色空間で計算する
//
// 乾燥レイヤーの合成は湿レイヤーと無関係なので、compute の入口 dried_cache_main がレンダ格子の合成結果を
// dried_cache へ焼き、fs_main はそれを読むだけにする(作り直す時機は gpu/callback.rs の encode_frame)

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

// 画面いっぱいの三角形(頂点バッファ不要)
@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var out: VsOut;
    let uv = vec2f(f32((vi << 1u) & 2u), f32(vi & 2u));
    out.pos = vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2f(uv.x, 1.0 - uv.y);
    return out;
}

@group(0) @binding(0) var water_tex: texture_2d<f32>;
@group(0) @binding(1) var susp_tex: texture_2d<f32>;
@group(0) @binding(2) var dep_tex: texture_2d<f32>;
@group(0) @binding(3) var<uniform> params: SimParams;
// mixbox latent(crates/pigment の global_latents / Palette::pigment_latents と同レイアウト):
//   先頭 GLOBAL_LATENTS=6: [0],[1]=紙色 / [2],[3]=白(R_w)/ [4],[5]=黒(R_b)
//   パレット枠(pal ごとに PIGMENT_LATENTS=8): 顔料 i は [pal_base(pal)+2i]=(c0..c3), [+2i+1]=RGB 残差
//   pal = 0..MAX_LAYERS-1 は乾燥レイヤーのスロット別(乾かした瞬間に記録)、LIVE_PALETTE は湿レイヤー
@group(0) @binding(4) var<uniform> latents: array<vec4f, LATENT_TOTAL>;
fn pal_base(pal: u32) -> u32 { return GLOBAL_LATENTS + pal * PIGMENT_LATENTS; }
@group(0) @binding(5) var paper_tex: texture_2d<f32>;
// スライス = レイヤースロット(dried_cache_main だけが読む)
@group(0) @binding(6) var dried_tex: texture_2d_array<f32>;
// crates/gpu/src/lib.rs の LayerUniform と同レイアウト。添字 k は下から k 番目のレイヤー
// (order = スロット番号、visible_mask の bit k = 可視性、density = 濃度倍率)。
// has_base = 1 なら合成を紙ではなく下地(base_tex)から始める。
// force_mode = 0 は params.compose_mode に従い、1 / 2 は乗算 / KM で焼く(下地の統合が両方式を焼くため)
struct LayerUniform {
    count: u32,
    visible_mask: u32,
    has_base: u32,
    force_mode: u32,
    order: array<vec4u, LAYER_ORDER_VEC4S>,
    density: array<vec4f, LAYER_ORDER_VEC4S>,
};
@group(0) @binding(7) var<uniform> layers: LayerUniform;
// 下の乾燥レイヤーを焼き固めた合成結果(レンダ格子)。スライス 0 = 乗算の透過率の積 / 1 = KM 反射率(リニア)
@group(0) @binding(15) var base_tex: texture_2d_array<f32>;
// 乾燥レイヤーの合成キャッシュ(レンダ格子、rgb)。fs_main は 13 で読み、dried_cache_main は 14 へ書く(別の bind group)
@group(0) @binding(13) var dried_cache: texture_2d<f32>;
@group(0) @binding(14) var dried_cache_out: texture_storage_2d<rgba16float, write>;
// 線画: r = インク濃度 0..1
@group(0) @binding(8) var pencil_tex: texture_2d<f32>;
@group(0) @binding(9) var pen_tex: texture_2d<f32>;
@group(0) @binding(10) var highlight_tex: texture_2d<f32>;
// 画面 uv → キャンバス uv: canvas_uv = center + S⁻¹·R(θ)·S·(uv − 0.5)·span、S = diag(aspect, 1)。
// 縦横同じ尺度の空間へ写してから回すので、長方形のキャンバスで回転がせん断にならない
struct ViewUniform {
    center: vec2f,
    span: f32,
    cos_t: f32,
    sin_t: f32,
    aspect: f32,
    // Rust 側の _pad: [f32; 2] と同じ 32B
    _pad0: f32,
    _pad1: f32,
};
// キャンバス外(回転・パンではみ出した領域)の背景色
const BG_COLOR: vec3f = vec3f(0.16, 0.16, 0.17);
@group(0) @binding(11) var<uniform> view: ViewUniform;
@group(0) @binding(12) var<storage, read> tile_active: array<u32>;

// 黒 → 青 → シアン → 白
fn heatmap(x: f32) -> vec3f {
    let t = clamp(x, 0.0, 1.0);
    let c0 = vec3f(0.0, 0.0, 0.0);
    let c1 = vec3f(0.1, 0.25, 0.8);
    let c2 = vec3f(0.1, 0.75, 0.9);
    let c3 = vec3f(1.0, 1.0, 1.0);
    if (t < 0.33) {
        return mix(c0, c1, t / 0.33);
    }
    if (t < 0.66) {
        return mix(c1, c2, (t - 0.33) / 0.33);
    }
    return mix(c2, c3, (t - 0.66) / 0.34);
}

fn hsv2rgb(h: f32, s: f32, v: f32) -> vec3f {
    let k = (vec3f(5.0, 3.0, 1.0) + h * 6.0) % vec3f(6.0);
    return v - v * s * clamp(min(k, 4.0 - k), vec3f(0.0), vec3f(1.0));
}

// mixbox の latent → RGB 多項式(eval_polynomial)の WGSL 移植。
// (c) 2022 Secret Weapons, CC BY-NC 4.0(mixbox クレート同梱の係数をそのまま使用)
fn mixbox_eval(z: vec4f) -> vec3f {
    let c0 = z.x;
    let c1 = z.y;
    let c2 = z.z;
    let c3 = z.w;
    let c00 = c0 * c0;
    let c11 = c1 * c1;
    let c22 = c2 * c2;
    let c33 = c3 * c3;
    let c01 = c0 * c1;
    let c02 = c0 * c2;
    let c12 = c1 * c2;

    var rgb = vec3f(0.0);
    rgb += (c0 * c00) * vec3f(0.07717053, 0.02826978, 0.24832992);
    rgb += (c1 * c11) * vec3f(0.95912302, 0.80256528, 0.03561839);
    rgb += (c2 * c22) * vec3f(0.74683774, 0.04868586, 0.00000000);
    rgb += (c3 * c33) * vec3f(0.99518138, 0.99978149, 0.99704802);
    rgb += (c00 * c1) * vec3f(0.04819146, 0.83363781, 0.32515377);
    rgb += (c01 * c1) * vec3f(-0.68146950, 1.46107803, 1.06980936);
    rgb += (c00 * c2) * vec3f(0.27058419, -0.15324870, 1.98735057);
    rgb += (c02 * c2) * vec3f(0.80478189, 0.67093710, 0.18424500);
    rgb += (c00 * c3) * vec3f(-0.35031003, 1.37855826, 3.68865000);
    rgb += (c0 * c33) * vec3f(1.05128046, 1.97815239, 2.82989073);
    rgb += (c11 * c2) * vec3f(3.21607125, 0.81270228, 1.03384539);
    rgb += (c1 * c22) * vec3f(2.78893374, 0.41565549, -0.04487295);
    rgb += (c11 * c3) * vec3f(3.02162577, 2.55374103, 0.32766114);
    rgb += (c1 * c33) * vec3f(2.95124691, 2.81201112, 1.17578442);
    rgb += (c22 * c3) * vec3f(2.82677043, 0.79933038, 1.81715262);
    rgb += (c2 * c33) * vec3f(2.99691099, 1.22593053, 1.80653661);
    rgb += (c01 * c2) * vec3f(1.87394106, 2.05027182, -0.29835996);
    rgb += (c01 * c3) * vec3f(2.56609566, 7.03428198, 0.62575374);
    rgb += (c02 * c3) * vec3f(4.08329484, -1.40408358, 2.14995522);
    rgb += (c12 * c3) * vec3f(6.00078678, 2.55552042, 1.90739502);
    return rgb;
}

// 4顔料の濃度を被覆率に変換し、下地(z_base = 紙 or 白の latent ペア)と latent 空間で混合してから RGB へ戻す。
// pal = 使う顔料パレット枠
fn render_conc(conc_in: vec4f, z_base: vec4f, z_base_res: vec4f, pal: u32) -> vec3f {
    let conc = max(conc_in, vec4f(0.0));
    let total = conc.x + conc.y + conc.z + conc.w;
    // Beer-Lambert 風の飽和
    let cover = 1.0 - exp(-params.pigment_density * total);

    var z_mix = (1.0 - cover) * z_base;
    var z_res = (1.0 - cover) * z_base_res;
    if (total > 1e-6) {
        let w = conc * (cover / total);
        let pb = pal_base(pal);
        for (var i = 0u; i < 4u; i++) {
            z_mix += w[i] * latents[pb + 2u * i];
            z_res += w[i] * latents[pb + 2u * i + 1u];
        }
    }
    return clamp(mixbox_eval(z_mix) + z_res.xyz, vec3f(0.0), vec3f(1.0));
}

fn render_paper(water: f32, conc: vec4f) -> vec3f {
    var color = render_conc(conc, latents[0], latents[1], LIVE_PALETTE);
    // 濡れている場所をわずかに暗く(水だけのストロークも見えるように)
    color *= 1.0 - 0.12 * clamp(water, 0.0, 1.0);
    return color;
}

// p はシミュ座標。キャッシュはレンダ格子
fn dried_factor(p: vec2f) -> vec3f {
    return load_bilinear(dried_cache, p * RENDER_SCALE).rgb;
}

fn srgb_to_linear(c: vec3f) -> vec3f {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3f(2.4));
    return select(lo, hi, c > vec3f(0.04045));
}

fn linear_to_srgb(c: vec3f) -> vec3f {
    let x = clamp(c, vec3f(0.0), vec3f(1.0));
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3f(1.0 / 2.4)) - 0.055;
    return select(lo, hi, x > vec3f(0.0031308));
}

// 濃度 conc の1層を、リニア反射率 r_below の下地の上に KM で重ねた反射率(リニア)。
// 合成式 R = R_top + T²·R_below/(1−R_top·R_below)
fn km_over_conc(conc: vec4f, r_below: vec3f, pal: u32) -> vec3f {
    let rw = srgb_to_linear(render_conc(conc, latents[2], latents[3], pal));
    let rb = srgb_to_linear(render_conc(conc, latents[4], latents[5], pal));
    let r_top = rb;
    let t2 = max(rw - rb, vec3f(0.0)) * (vec3f(1.0) - rb);
    let denom = max(vec3f(1.0) - r_top * r_below, vec3f(1e-4));
    return r_top + t2 * r_below / denom;
}

// 紙+乾燥レイヤーまでの反射率はキャッシュから読み、湿レイヤーを最上に重ねる
fn km_composite(water: f32, conc: vec4f, p: vec2f) -> vec3f {
    var r = load_bilinear(dried_cache, p * RENDER_SCALE).rgb;
    r = km_over_conc(conc, r, LIVE_PALETTE);
    var color = linear_to_srgb(r);
    color *= 1.0 - 0.12 * clamp(water, 0.0, 1.0);
    return color;
}

fn compose(water: f32, conc: vec4f, p: vec2f) -> vec3f {
    if (params.compose_mode == 1u) {
        return km_composite(water, conc, p);
    }
    return render_paper(water, conc) * dried_factor(p);
}

// 4×4 ブロック blk(左上 = 補間する左上テクセルの左上隣)の中央4テクセルそれぞれに edge_aa_conc を掛け、
// 端数 f でバイリニア補間する。ブロック全体で「色がある」が揃っていれば edge_aa_conc はどの角でも中心を返すので、判定だけで済ませる
fn aa_bilinear(blk: array<vec4f, 16>, f: vec2f) -> vec4f {
    let first = params.pigment_density * dot(max(blk[0], vec4f(0.0)), vec4f(1.0)) > EDGE_AA_PRESENCE;
    var uniform = true;
    for (var i = 1; i < 16; i++) {
        let p = params.pigment_density * dot(max(blk[i], vec4f(0.0)), vec4f(1.0)) > EDGE_AA_PRESENCE;
        uniform = uniform && (p == first);
    }
    if (uniform) {
        let c = array<vec4f, 4>(max(blk[5], vec4f(0.0)), max(blk[6], vec4f(0.0)),
                                max(blk[9], vec4f(0.0)), max(blk[10], vec4f(0.0)));
        return mix(mix(c[0], c[1], f.x), mix(c[2], c[3], f.x), f.y);
    }
    var corner: array<vec4f, 4>;
    for (var k = 0; k < 4; k++) {
        let ox = k & 1;
        let oy = k >> 1u;
        var nb: array<vec4f, 9>;
        for (var dy = 0; dy < 3; dy++) {
            for (var dx = 0; dx < 3; dx++) {
                nb[dy * 3 + dx] = blk[(oy + dy) * 4 + ox + dx];
            }
        }
        corner[k] = edge_aa_conc(nb, params.pigment_density, params.edge_aa);
    }
    return mix(mix(corner[0], corner[1], f.x), mix(corner[2], corner[3], f.x), f.y);
}

// p = シミュ座標
fn wet_conc_aa(p: vec2f) -> vec4f {
    if (params.edge_aa <= 0.0) {
        return load_bilinear(susp_tex, p) + load_bilinear(dep_tex, p);
    }
    let q = p - 0.5;
    let base = floor(q);
    let i0 = vec2i(base) - vec2i(1);
    var blk: array<vec4f, 16>;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let ip = i0 + vec2i(x, y);
            blk[y * 4 + x] = load_clamped(susp_tex, ip) + load_clamped(dep_tex, ip);
        }
    }
    return aa_bilinear(blk, q - base);
}

// 合成順は 紙→乾燥→湿→鉛筆→ペン→ハイライト。インク濃度 r がアルファ
fn apply_lines(color_in: vec3f, p: vec2f) -> vec3f {
    var color = color_in;
    let q = p * RENDER_SCALE;
    let pencil = load_bilinear(pencil_tex, q).r;
    let pen = load_bilinear(pen_tex, q).r;
    color = mix(color, vec3f(0.42, 0.42, 0.44), pencil * f32(params.show_pencil));
    color = mix(color, vec3f(0.08, 0.08, 0.10), pen * f32(params.show_pen));
    let hi = load_bilinear(highlight_tex, q).r;
    color = mix(color, vec3f(1.0), clamp(hi, 0.0, 1.0) * f32(params.show_highlight));
    return color;
}

// 乾燥レイヤー slot の濃度を、縁のアンチエイリアスを掛けてからバイリニア補間する。
// cell = 補間の左上テクセル、f = 端数(cell + f = p − 0.5)。
// 「色がある」の判定は濃度倍率を掛ける前の濃度で行う(判定を固定すれば edge_aa_conc は濃度に線形なので、
// 倍率は後から掛けても同じ。倍率で縁の位置が動かない)。
// f = 0(比 1 ではレンダ画素中心がシミュのテクセル中心に重なる)は cell の 3×3 だけ読む
fn dried_conc_aa(cell: vec2i, f: vec2f, slot: u32) -> vec4f {
    let hi = vec2i(textureDimensions(dried_tex)) - 1;
    if (params.edge_aa <= 0.0) {
        let c00 = max(textureLoad(dried_tex, clamp(cell, vec2i(0), hi), slot, 0), vec4f(0.0));
        let c10 = max(textureLoad(dried_tex, clamp(cell + vec2i(1, 0), vec2i(0), hi), slot, 0), vec4f(0.0));
        let c01 = max(textureLoad(dried_tex, clamp(cell + vec2i(0, 1), vec2i(0), hi), slot, 0), vec4f(0.0));
        let c11 = max(textureLoad(dried_tex, clamp(cell + vec2i(1, 1), vec2i(0), hi), slot, 0), vec4f(0.0));
        return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
    }
    if (all(f == vec2f(0.0))) {
        var nb: array<vec4f, 9>;
        for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                let q = clamp(cell + vec2i(dx, dy), vec2i(0), hi);
                nb[(dy + 1) * 3 + dx + 1] = textureLoad(dried_tex, q, slot, 0);
            }
        }
        return edge_aa_conc(nb, params.pigment_density, params.edge_aa);
    }
    let i0 = cell - vec2i(1);
    var blk: array<vec4f, 16>;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            blk[y * 4 + x] = textureLoad(dried_tex, clamp(i0 + vec2i(x, y), vec2i(0), hi), slot, 0);
        }
    }
    return aa_bilinear(blk, f);
}

// 乾燥レイヤーの合成キャッシュを焼く(1 invocation = レンダ格子の 1 画素)。
// 乾燥スライスはシミュ格子なので、画素中心のシミュ座標で評価する。
// 乾いた層は縁を階段のまま持つので、各層に縁のアンチエイリアスを掛けてから重ねる。
// 下地(base_tex)はこのキャッシュを焼き固めたものなので、AA 済みとしてそのまま使う
@compute @workgroup_size(8, 8)
fn dried_cache_main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(dried_cache_out);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let ip = vec2i(gid.xy);
    let q = (vec2f(gid.xy) + 0.5) / RENDER_SCALE - 0.5;
    let cell = vec2i(floor(q));
    let f = q - floor(q);
    let km = select(params.compose_mode == 1u, layers.force_mode == 2u, layers.force_mode != 0u);
    // 出発点: 下地があればそれ、なければ紙(KM は紙の反射率。濃度 0 なので pal は不問 / 乗算は白=1)
    var acc = vec3f(1.0);
    if (layers.has_base != 0u) {
        acc = textureLoad(base_tex, ip, select(0, 1, km), 0).rgb;
    } else if (km) {
        acc = srgb_to_linear(render_conc(vec4f(0.0), latents[0], latents[1], LIVE_PALETTE));
    }
    for (var k = 0u; k < min(layers.count, MAX_LAYERS); k++) {
        if ((layers.visible_mask & (1u << k)) == 0u) {
            continue;
        }
        let slot = layers.order[k >> 2u][k & 3u];
        let conc = dried_conc_aa(cell, f, slot) * layers.density[k >> 2u][k & 3u];
        if (km) {
            acc = km_over_conc(conc, acc, slot);
        } else {
            acc *= render_conc(conc, latents[2], latents[3], slot);
        }
    }
    textureStore(dried_cache_out, ip, vec4f(acc, 1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let dims = vec2f(textureDimensions(water_tex));
    let d = (in.uv - vec2f(0.5)) * vec2f(view.aspect, 1.0);
    let dr = vec2f(d.x * view.cos_t - d.y * view.sin_t,
                   d.x * view.sin_t + d.y * view.cos_t) / vec2f(view.aspect, 1.0);
    let cuv = view.center + dr * view.span;
    let outside = any(cuv < vec2f(0.0)) || any(cuv > vec2f(1.0));
    let p = cuv * dims;
    let cell = load_bilinear(water_tex, p);
    let susp = load_bilinear(susp_tex, p);
    let dep = load_bilinear(dep_tex, p);
    let water = cell.r;
    let vel = cell.gb;

    var color: vec3f;
    switch params.display_mode {
        case 1u: {
            color = heatmap(water * params.display_gain);
        }
        case 2u: {
            let speed = length(vel) * params.display_gain;
            let hue = atan2(vel.y, vel.x) / 6.2831853 + 0.5;
            color = hsv2rgb(hue, 1.0, clamp(speed, 0.0, 1.0));
        }
        case 3u: {
            color = apply_lines(compose(water, wet_conc_aa(p), p), p);
            if (is_wet(cell)) {
                color = mix(color, vec3f(0.15, 0.35, 0.95), 0.3);
            }
        }
        case 4u: {
            color = heatmap(dot(susp, vec4f(1.0)) * params.display_gain);
        }
        case 5u: {
            color = heatmap(dot(dep, vec4f(1.0)) * params.display_gain);
        }
        case 6u: {
            let h = load_bilinear(paper_tex, p).r;
            color = vec3f(clamp(h * params.display_gain, 0.0, 1.0));
        }
        case 7u: {
            // 計算中のタイル=緑 / コピーだけのタイル=青 / 何もしないタイル=暗く + タイル格子
            color = apply_lines(compose(water, wet_conc_aa(p), p), p);
            let tp = vec2u(clamp(p, vec2f(0.0), dims - 1.0));
            let tile = tile_active[tile_index_of(tp)];
            if (tile == TILE_ACTIVE) {
                color = mix(color, vec3f(0.15, 0.95, 0.30), 0.22);
            } else if (tile == TILE_COPY) {
                color = mix(color * 0.6, vec3f(0.15, 0.35, 0.95), 0.25);
            } else {
                color *= 0.45;
            }
            let inpx = tp % TILE_SIZE;
            if (inpx.x == 0u || inpx.y == 0u) {
                color = mix(color, vec3f(0.0), 0.35);
            }
        }
        default: {
            color = apply_lines(compose(water, wet_conc_aa(p), p), p);
        }
    }
    return vec4f(select(color, BG_COLOR, outside), 1.0);
}
