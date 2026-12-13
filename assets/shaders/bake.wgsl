// bake.wgsl — 「乾かす」= 定着パス。手動ボタンで 1 回だけ走る。
// 湿レイヤーの顔料(浮遊+沈着)を乾燥レイヤー(binding 9 = texture array の1スライス)へ焼き込み、
// 湿レイヤーを全ゼロに戻す。焼き込みで dry_shift(薄くなる)/ dry_gran(粒状感)/ dry_edge(縁の濃さ)を掛ける。
// 縁のアンチエイリアスはここでは掛けない(乾いた層は階段の縁のまま持ち、display.wgsl の dried_cache_main が掛ける)
// binding は共通レイアウトの 0..6, 8 + 専用の 9(7 は使わない)

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(5) var dst_dep: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
@group(0) @binding(9) var dst_layer: texture_storage_2d<rgba32float, write>;

// 顔料被覆率(display.wgsl の cover と同式)。縁の検出はこの知覚的な 0..1 の場で行う
// (生の濃度だと薄い水彩で縁が立たない)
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

    // 縁バンド max(cover − blur, 0): 顔料の縁のすぐ内側で正になる帯(幅 edge_radius)。
    // 濡れマスク基準にしないこと: マスクは顔料より広く、マスク縁は濃度ほぼゼロなので効かない。
    // 被覆率基準なら Fast Dry 後(マスク=0)でも効く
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

    // 凹部(h=0)で ×(1+gran)、凸部(h=1)で ×(1−gran)
    let h = textureLoad(paper_tex, ip, 0).r;
    let gran = max(1.0 + params.dry_gran * (1.0 - 2.0 * h), 0.0);

    let conc = max(susp + dep, vec4f(0.0));
    let baked = conc * params.dry_shift * gran * (1.0 + params.dry_edge * band);
    textureStore(dst_layer, ip, baked);

    textureStore(dst_water, ip, vec4f(0.0));
    textureStore(dst_susp, ip, vec4f(0.0));
    textureStore(dst_dep, ip, vec4f(0.0));
}
