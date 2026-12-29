@group(0) @binding(0) var src_water: texture_2d<f32>;
// common.wgsl の pressure_curve が params を参照するため束ねる
@group(0) @binding(1) var<uniform> params: SimParams;
@group(0) @binding(2) var<storage, read_write> peak_bits: atomic<u32>;

const BLOCK: u32 = 8u;

// 0 以上の f32 は、ビット列を整数として比べても大小が変わらない
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(src_water);
    let origin = gid.xy * BLOCK;
    if (origin.x >= dims.x || origin.y >= dims.y) {
        return;
    }
    let end = min(origin + BLOCK, dims);
    var peak = 0.0;
    for (var y = origin.y; y < end.y; y++) {
        for (var x = origin.x; x < end.x; x++) {
            let cell = textureLoad(src_water, vec2u(x, y), 0);
            // 濡れていないセルの水は蒸発しないので、数えるといつまでも着かない
            if (is_wet(cell)) {
                peak = max(peak, cell.r);
            }
        }
    }
    if (peak > 0.0) {
        atomicMax(&peak_bits, bitcast<u32>(peak));
    }
}
