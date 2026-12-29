// 沈着顔料は transfer.wgsl の脱着で自然に再浮遊するので、ここでは触らない

// splat バッファの先頭を借りる。crates/gpu-wire/src/lib.rs の FloodHeader と同レイアウト(16 バイト)
struct Flood {
    count: u32,
    water: f32,
    _pad0: u32,
    _pad1: u32,
    outline: array<vec2f>,
};

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(5) var dst_dep: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> flood: Flood;

// 輪の終わりが始めを越えて重なった所に穴を空けないよう、偶奇ではなく回った数で決める
fn winding(p: vec2f) -> i32 {
    var turns = 0;
    var a = flood.outline[flood.count - 1u];
    for (var i = 0u; i < flood.count; i++) {
        let b = flood.outline[i];
        if ((a.y <= p.y) != (b.y <= p.y)) {
            let side = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);
            if (b.y > a.y && side > 0.0) {
                turns += 1;
            } else if (b.y < a.y && side < 0.0) {
                turns -= 1;
            }
        }
        a = b;
    }
    return turns;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(src_water);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let ip = vec2i(gid.xy);
    var cell = textureLoad(src_water, ip, 0);
    if (winding(vec2f(gid.xy) + 0.5) != 0) {
        cell = vec4f(max(cell.r, flood.water), cell.gb, 1.0);
    }
    textureStore(dst_water, ip, cell);
    textureStore(dst_susp, ip, textureLoad(src_susp, ip, 0));
    textureStore(dst_dep, ip, textureLoad(src_dep, ip, 0));
}
