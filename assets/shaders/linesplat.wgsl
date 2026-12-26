// 蓄積は「目標濃度への max」なので、splat が密でも一定の線濃度に収束する。線画テクスチャと pen_base はレンダ格子、
// splat の位置と半径はシミュのテクセル単位

// 1画素を下回る線が画素中心を外れて点線に欠けないよう、半径をここで止めて細さの分だけ薄くする
const PEN_MIN_RADIUS: f32 = 0.7;

@group(0) @binding(0) var line_tex: texture_storage_2d<r32float, read_write>;
@group(0) @binding(1) var<uniform> params: SimParams;
@group(0) @binding(2) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(3) var paper_tex: texture_2d<f32>;
@group(0) @binding(4) var pen_base: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let origin = vec2u(splat_buf.line_origin & 0xffffu, splat_buf.line_origin >> 16u) * 8u;
    let px = gid.xy + origin;
    let dims = textureDimensions(line_tex);
    if (px.x >= dims.x || px.y >= dims.y) {
        return;
    }
    let ip = vec2i(px);
    let sim_size = textureDimensions(paper_tex);
    let scale = render_scale(dims, sim_size);
    let p = (vec2f(px) + 0.5) / scale;
    let paper_last = vec2i(sim_size) - 1;
    let h = textureLoad(paper_tex, clamp(vec2i(floor(p)), vec2i(0), paper_last), 0).r;
    var ink = textureLoad(line_tex, ip).r;
    let under = textureLoad(pen_base, ip, 0).r;

    // SimParams::line_radius と同じ対応
    let eraser = params.line_eraser == 1u;
    var base_radius = select(params.pencil_radius, params.pencil_eraser_radius, eraser);
    if (params.line_mode == 1u) {
        base_radius = select(params.pen_radius, params.pen_eraser_radius, eraser);
    } else if (params.line_mode == 2u) {
        base_radius = select(params.highlight_radius, params.highlight_eraser_radius, eraser);
    }

    for (var i = 0u; i < splat_buf.count; i++) {
        let s = splat_buf.splats[i];
        let press = pressure_curve(s.pressure);
        let radius = max(base_radius * mix(1.0, press, params.pressure_radius), 0.5);
        let dist = distance(p, s.pos);

        var deposit = 0.0;
        if (params.line_mode == 1u) {
            let r_raw = base_radius * mix(1.0, press, params.pressure_radius) * scale;
            let r = max(r_raw, PEN_MIN_RADIUS);
            let cover = clamp(r + 0.5 - dist * scale, 0.0, 1.0);
            deposit = cover * params.pen_strength * clamp(r_raw / PEN_MIN_RADIUS, 0.0, 1.0);
        } else if (params.line_mode == 2u) {
            let band = 1.0 / scale;
            let cover = 1.0 - smoothstep(radius - band, radius, dist);
            deposit = cover * params.highlight_strength * mix(1.0, press, params.pressure_pigment);
        } else {
            let cover = 1.0 - smoothstep(radius * 0.4, radius, dist);
            let gran = mix(1.0, h, params.pencil_gran);
            deposit = cover * params.pencil_strength * mix(1.0, press, params.pressure_pigment) * gran;
        }

        if (params.line_eraser == 1u) {
            ink -= deposit;
        } else if (params.line_mode == 1u) {
            ink = max(ink, under + deposit * (1.0 - under));
        } else {
            ink = max(ink, deposit);
        }
    }

    textureStore(line_tex, ip, vec4f(clamp(ink, 0.0, 1.0), 0.0, 0.0, 0.0));
}
