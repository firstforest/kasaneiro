// linexform.wgsl — 線画(鉛筆/ペン/ハイライト)の範囲の変形(拡大縮小・移動・回転)の compute パス。
// 元の絵(base_tex = 変形を始めたときの線画の複製)から対象の線画テクスチャを作り直す:
//   1. 矩形 src の中を切り取る(0 にする)
//   2. 矩形 dst をその中心まわりに回した中へ、src の中身を引き伸ばして重ねる
//      (元からそこにあった線とは max で合わせる)
// base_tex を読んで line_tex へ書くだけなので、同じ元の絵に何度掛けても結果は dst だけで決まる
// (ドラッグ中は毎フレーム掛け直してプレビューにする)。
//
// bind group は linesplat.wgsl と同じもの(Raster レイアウト)を使う。binding 2 は splat バッファの
// 先頭を LineXform として読み、binding 4(pen_base)が元の絵。binding 1(params)は連結される
// common.wgsl の関数が参照するので宣言だけ置く。binding 3 は使わない。
// 矩形はレンダ格子の画素の座標(Rust の LineTransform::pixel_rects が丸める)。
// dispatch は src と、回した dst を覆う範囲だけ(LineXform.origin がその左上の画素)。

struct LineXform {
    // [min_x, min_y, max_x, max_y]
    src: vec4f,
    dst: vec4f,
    origin: vec2u,
    // 回転角の (cos, sin)。dst の中心から見た点 (x, y) を (x·cos − y·sin, x·sin + y·cos) へ写す
    rot: vec2f,
}

// 縮小で dst の1画素に集める src のサンプル数の上限(1軸あたり)。これより強い縮小は間引きになる
const MAX_TAPS: i32 = 8;

@group(0) @binding(0) var line_tex: texture_storage_2d<r32float, read_write>;
@group(0) @binding(1) var<uniform> params: SimParams;
@group(0) @binding(2) var<storage, read> xf: LineXform;
@group(0) @binding(4) var base_tex: texture_2d<f32>;

fn in_rect(p: vec2f, r: vec4f) -> bool {
    return p.x >= r.x && p.y >= r.y && p.x < r.z && p.y < r.w;
}

// 元の絵の画素。src の外(選んでいない線)は拾わない
fn src_texel(ip: vec2i) -> f32 {
    if (!in_rect(vec2f(ip) + 0.5, xf.src)) {
        return 0.0;
    }
    let last = vec2i(textureDimensions(base_tex)) - 1;
    return textureLoad(base_tex, clamp(ip, vec2i(0), last), 0).r;
}

// 画素の座標 p での元の絵(バイリニア)
fn src_bilinear(p: vec2f) -> f32 {
    let q = p - 0.5;
    let i = vec2i(floor(q));
    let f = q - floor(q);
    let top = mix(src_texel(i), src_texel(i + vec2i(1, 0)), f.x);
    let bottom = mix(src_texel(i + vec2i(0, 1)), src_texel(i + vec2i(1, 1)), f.x);
    return mix(top, bottom, f.y);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let px = gid.xy + xf.origin;
    let dims = textureDimensions(line_tex);
    if (px.x >= dims.x || px.y >= dims.y) {
        return;
    }
    let ip = vec2i(px);
    let c = vec2f(px) + 0.5;

    var ink = textureLoad(base_tex, ip, 0).r;
    if (in_rect(c, xf.src)) {
        ink = 0.0;
    }
    // 回転を戻して、回す前の dst の中での位置にする
    let dst_center = (xf.dst.xy + xf.dst.zw) * 0.5;
    let d = c - dst_center;
    let local = dst_center + vec2f(d.x * xf.rot.x + d.y * xf.rot.y, d.y * xf.rot.x - d.x * xf.rot.y);
    if (in_rect(local, xf.dst)) {
        // dst の1画素が覆う src の範囲を、その大きさに応じた数のサンプルで平均する
        // (縮小で細い線が画素の間に落ちて途切れないように)
        let step = (xf.src.zw - xf.src.xy) / (xf.dst.zw - xf.dst.xy);
        let center = xf.src.xy + (local - xf.dst.xy) * step;
        let taps = clamp(vec2i(ceil(step)), vec2i(1), vec2i(MAX_TAPS));
        var sum = 0.0;
        for (var j = 0; j < taps.y; j++) {
            for (var i = 0; i < taps.x; i++) {
                let offset = (vec2f(f32(i), f32(j)) + 0.5) / vec2f(taps) - 0.5;
                sum += src_bilinear(center + offset * step);
            }
        }
        ink = max(ink, sum / f32(taps.x * taps.y));
    }

    textureStore(line_tex, ip, vec4f(clamp(ink, 0.0, 1.0), 0.0, 0.0, 0.0));
}
