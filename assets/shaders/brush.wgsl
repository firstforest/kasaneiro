@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(12) var<storage, read_write> brush: Brush;
@group(0) @binding(13) var<storage, read_write> flow: BrushFlow;

const LN2: f32 = 0.6931472;

// 容量は「半径 r の筆の満タンの室が half_length × (r / BRUSH_REF_RADIUS)^brush_size_hold 塗ると半分になる」量。
// SimParams::brush_length と同じ式
fn capacity(half_length: f32, w_sat: f32) -> f32 {
    let r = max(params.brush_radius, 0.5);
    let length = half_length * pow(r / BRUSH_REF_RADIUS, max(params.brush_size_hold, 0.0));
    return length * CROSS_RATIO * r * w_sat / LN2;
}

fn clamp_water(w: f32) -> f32 {
    return clamp(w, 0.0, 1.0);
}

fn clamp_pigment(p: vec4f) -> vec4f {
    let q = max(p, vec4f(0.0));
    let total = q.x + q.y + q.z + q.w;
    if (total > PIGMENT_MAX) {
        return q * (PIGMENT_MAX / total);
    }
    return q;
}

@compute @workgroup_size(1)
fn main() {
    let flow_water = f32(atomicLoad(&flow.amount[0])) / FLOW_SCALE;
    let flow_pigment = vec4f(
        f32(atomicLoad(&flow.amount[1])),
        f32(atomicLoad(&flow.amount[2])),
        f32(atomicLoad(&flow.amount[3])),
        f32(atomicLoad(&flow.amount[4])),
    ) / FLOW_PIGMENT_SCALE;
    for (var i = 0u; i < 5u; i++) {
        atomicStore(&flow.amount[i], 0);
    }

    let w_sat = params.brush_water * SAT_RATIO;
    if (params.brush_hold <= 0.0 || params.brush_tip <= 0.0 || w_sat <= 0.0) {
        return;
    }
    let tip_cap = capacity(params.brush_tip, w_sat);
    let belly_cap = capacity(params.brush_hold, w_sat);
    // 満タンの室の標準の1回分が、紙の上で濃さ brush_pigment ÷ brush_water になる単位
    let pigment_per_water = max(params.brush_pigment, 1e-6) / params.brush_water;

    var tip_water = brush.tip_water + flow_water / tip_cap;
    var tip_pigment = brush.tip_pigment + flow_pigment / (tip_cap * pigment_per_water);
    // BrushFrame::drag の予測が出しすぎを防ぐが、丸めではみ出した分は 0 で止める
    if (tip_water <= 0.0) {
        tip_water = 0.0;
        tip_pigment = vec4f(0.0);
    }

    var belly_water = brush.belly_water;
    var belly_pigment = brush.belly_pigment;
    let gap = belly_water - tip_water;
    if (gap > 0.0 && params.brush_refill_time > 0.0 && splat_buf.brush_dt > 0.0) {
        let k = 1.0 - exp(-splat_buf.brush_dt / params.brush_refill_time);
        let moved = k * gap * tip_cap * belly_cap / (tip_cap + belly_cap);
        let out_frac = min(moved / belly_cap / belly_water, 1.0);
        let moved_pigment = belly_pigment * out_frac;
        belly_water -= belly_water * out_frac;
        belly_pigment -= moved_pigment;
        tip_water += moved / tip_cap;
        tip_pigment += moved_pigment * (belly_cap / tip_cap);
    }

    brush.tip_water = clamp_water(tip_water);
    brush.tip_pigment = clamp_pigment(tip_pigment);
    brush.belly_water = clamp_water(belly_water);
    brush.belly_pigment = clamp_pigment(belly_pigment);
}
