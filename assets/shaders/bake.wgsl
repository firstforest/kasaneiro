@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(5) var dst_dep: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
@group(0) @binding(9) var dst_layer: texture_storage_2d<rgba32float, write>;

// mix_mixbox.wgsl の mix_color の cover と同式。生の濃度だと薄い水彩で縁が立たないので、知覚的な 0..1 の場で縁を検出する
fn cover_at(ip: vec2i) -> f32 {
    let s = load_clamped(src_susp, ip);
    let d = load_clamped(src_dep, ip);
    let total = max(s.x + s.y + s.z + s.w + d.x + d.y + d.z + d.w, 0.0);
    return 1.0 - exp(-params.pigment_density * total);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(src_water);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let ip = vec2i(gid.xy);
    let susp = textureLoad(src_susp, ip, 0);
    let dep = textureLoad(src_dep, ip, 0);

    // 縁は濡れマスクではなく被覆率で取る。マスクは顔料より広く、マスクの縁は濃度がほぼゼロなので効かない
    var band = 0.0;
    if (params.dry_edge > 0.0) {
        let cover = cover_at(ip);
        if (cover > 1e-4) {
            let r = i32(clamp(params.edge_radius, 1u, 8u));
            var sum = 0.0;
            var n = 0.0;
            for (var dy = -r; dy <= r; dy++) {
                for (var dx = -r; dx <= r; dx++) {
                    sum += cover_at(ip + vec2i(dx, dy));
                    n += 1.0;
                }
            }
            band = max(cover - sum / n, 0.0);
        }
    }

    let h = textureLoad(paper_tex, ip, 0).r;
    let gran = max(1.0 + params.dry_gran * (1.0 - 2.0 * h), 0.0);

    let conc = max(susp + dep, vec4f(0.0));
    let baked = conc * params.dry_shift * gran * (1.0 + params.dry_edge * band);
    textureStore(dst_layer, ip, baked);

    textureStore(dst_water, ip, vec4f(0.0));
    textureStore(dst_susp, ip, vec4f(0.0));
    textureStore(dst_dep, ip, vec4f(0.0));
}
