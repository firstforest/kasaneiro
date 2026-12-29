// 乗算は R/T を使わず透過率の積、KM は白地/黒地に置いた発色から R・T² を導く(crates/km の簡約)。リニア色空間で計算する

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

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
@group(0) @binding(5) var paper_tex: texture_2d<f32>;
@group(0) @binding(6) var dried_tex: texture_2d_array<f32>;
// crates/gpu-wire/src/lib.rs の LayerUniform と同レイアウト。添字は下から k 番目のレイヤー。
// force_mode = 0 は params.compose_mode に従い、1 / 2 は乗算 / KM で焼く
struct LayerUniform {
    count: u32,
    visible_mask: u32,
    has_base: u32,
    force_mode: u32,
    order: array<vec4u, LAYER_ORDER_VEC4S>,
    density: array<vec4f, LAYER_ORDER_VEC4S>,
};
@group(0) @binding(7) var<uniform> layers: LayerUniform;
// スライス 0 = 乗算の透過率の積 / 1 = KM 反射率(リニア)
@group(0) @binding(15) var base_tex: texture_2d_array<f32>;
@group(0) @binding(13) var dried_cache: texture_2d<f32>;
@group(0) @binding(14) var dried_cache_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var pencil_tex: texture_2d<f32>;
@group(0) @binding(9) var pen_tex: texture_2d<f32>;
@group(0) @binding(10) var highlight_tex: texture_2d<f32>;
// canvas_uv = center + S⁻¹·R(θ)·S·(uv − 0.5)·span、S = diag(aspect, 1)。crates/canvas の View と同じ式
struct ViewUniform {
    center: vec2f,
    span: f32,
    cos_t: f32,
    sin_t: f32,
    aspect: f32,
    show_water: f32,
    water_mark: f32,
};
const BG_COLOR: vec3f = vec3f(0.16, 0.16, 0.17);
@group(0) @binding(11) var<uniform> view: ViewUniform;
@group(0) @binding(12) var<storage, read> tile_active: array<u32>;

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

fn render_paper(water: f32, conc: vec4f) -> vec3f {
    var color = mix_color(conc, GROUND_PAPER, LIVE_PALETTE);
    color *= 1.0 - 0.12 * clamp(water, 0.0, 1.0);
    return color;
}

fn sim_to_render(sim_pos: vec2f) -> vec2f {
    return sim_pos * render_scale(textureDimensions(dried_cache), textureDimensions(water_tex));
}

fn dried_factor(p: vec2f) -> vec3f {
    return load_bilinear(dried_cache, sim_to_render(p)).rgb;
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

// R = R_top + T²·R_below/(1−R_top·R_below)
fn km_over_conc(conc: vec4f, r_below: vec3f, pal: u32) -> vec3f {
    let rw = srgb_to_linear(mix_color(conc, GROUND_WHITE, pal));
    let rb = srgb_to_linear(mix_color(conc, GROUND_BLACK, pal));
    let r_top = rb;
    let t2 = max(rw - rb, vec3f(0.0)) * (vec3f(1.0) - rb);
    let denom = max(vec3f(1.0) - r_top * r_below, vec3f(1e-4));
    return r_top + t2 * r_below / denom;
}

fn km_composite(water: f32, conc: vec4f, p: vec2f) -> vec3f {
    var r = load_bilinear(dried_cache, sim_to_render(p)).rgb;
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

// ブロック全体で「色がある」が揃っていれば edge_aa_conc はどの角でも中心を返すので、判定だけで済ませる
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

fn apply_lines(color_in: vec3f, p: vec2f) -> vec3f {
    var color = color_in;
    let q = sim_to_render(p);
    let pencil = load_bilinear(pencil_tex, q).r;
    let pen = load_bilinear(pen_tex, q).r;
    let pencil_color = vec3f(params.pencil_red, params.pencil_green, params.pencil_blue);
    color = mix(color, pencil_color, pencil * params.pencil_opacity * f32(params.show_pencil));
    color = mix(color, vec3f(0.08, 0.08, 0.10), pen * f32(params.show_pen));
    let hi = load_bilinear(highlight_tex, q).r;
    color = mix(color, vec3f(1.0), clamp(hi, 0.0, 1.0) * f32(params.show_highlight));
    return color;
}

// 「色がある」の判定は濃度倍率を掛ける前の濃度で行う(倍率で縁の位置が動かないように)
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

// 下地(base_tex)はこのキャッシュを焼き固めたものなので、縁のアンチエイリアスを掛け直さない
@compute @workgroup_size(8, 8)
fn dried_cache_main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(dried_cache_out);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let ip = vec2i(gid.xy);
    let q = (vec2f(gid.xy) + 0.5) / render_scale(dims, textureDimensions(dried_tex)) - 0.5;
    let cell = vec2i(floor(q));
    let f = q - floor(q);
    let km = select(params.compose_mode == 1u, layers.force_mode == 2u, layers.force_mode != 0u);
    var acc = vec3f(1.0);
    if (layers.has_base != 0u) {
        acc = textureLoad(base_tex, ip, select(0, 1, km), 0).rgb;
    } else if (km) {
        acc = srgb_to_linear(mix_color(vec4f(0.0), GROUND_PAPER, LIVE_PALETTE));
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
            acc *= mix_color(conc, GROUND_WHITE, slot);
        }
    }
    textureStore(dried_cache_out, ip, vec4f(acc, 1.0));
}

fn screen_to_canvas_uv(uv: vec2f) -> vec2f {
    let d = (uv - vec2f(0.5)) * vec2f(view.aspect, 1.0);
    let dr = vec2f(d.x * view.cos_t - d.y * view.sin_t,
                   d.x * view.sin_t + d.y * view.cos_t) / vec2f(view.aspect, 1.0);
    return view.center + dr * view.span;
}

// 青い絵の具の上でも読めるよう、絵は薄い灰色にして下に敷く
fn water_overlay(color: vec3f, cell: vec4f) -> vec3f {
    let picture = vec3f(mix(1.0, dot(color, vec3f(0.299, 0.587, 0.114)), 0.35));
    if (!is_wet(cell) || cell.r <= 0.0) {
        return picture;
    }
    let wetness = clamp(cell.r / max(params.brush_water * SAT_RATIO, 1e-6), 0.0, 1.0);
    let mark = view.water_mark;
    if (wetness > mark) {
        let above = (wetness - mark) / max(1.0 - mark, 1e-6);
        return mix(picture, mix(vec3f(0.25, 0.5, 0.95), vec3f(0.03, 0.1, 0.55), above), 0.85);
    }
    let below = wetness / max(mark, 1e-6);
    return mix(picture, vec3f(0.9, 0.5, 0.05), 0.45 + 0.4 * below);
}

fn canvas_color(cuv: vec2f) -> vec3f {
    if (any(cuv < vec2f(0.0)) || any(cuv > vec2f(1.0))) {
        return BG_COLOR;
    }
    let dims = vec2f(textureDimensions(water_tex));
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
            color = apply_lines(compose(water, wet_conc_aa(p), p), p);
            let tp = vec2u(clamp(p, vec2f(0.0), dims - 1.0));
            let tile = tile_active[tile_index_of(tp, textureDimensions(water_tex))];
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
    if (view.show_water > 0.5) {
        color = water_overlay(color, cell);
    }
    return color;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let pixel = vec2f(dpdx(in.uv.x), dpdy(in.uv.y));
    let cuv = screen_to_canvas_uv(in.uv);
    let pixel_reach = fwidth(cuv);
    let texels_per_pixel = length(dpdx(cuv) * vec2f(textureDimensions(water_tex)));
    let n = max(i32(round(texels_per_pixel)), 1);
    if (view.span <= 1.0 || n == 1) {
        return vec4f(canvas_color(cuv), 1.0);
    }
    if (any(cuv < -pixel_reach) || any(cuv > 1.0 + pixel_reach)) {
        return vec4f(BG_COLOR, 1.0);
    }
    var sum = vec3f(0.0);
    for (var y = 0; y < n; y++) {
        for (var x = 0; x < n; x++) {
            let offset = (vec2f(vec2i(x, y)) + 0.5) / f32(n) - 0.5;
            sum += srgb_to_linear(canvas_color(screen_to_canvas_uv(in.uv + offset * pixel)));
        }
    }
    return vec4f(linear_to_srgb(sum / f32(n * n)), 1.0);
}
