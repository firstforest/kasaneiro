// mix_mixbox.wgsl — 層「内」の混色(mixbox)。common.wgsl の後、display.wgsl の前に連結する。
// 満たす約束は crates/mix/src/lib.rs。params は display.wgsl の宣言を使う。

const GROUND_PAPER: u32 = 0u;
const GROUND_WHITE: u32 = 1u;
const GROUND_BLACK: u32 = 2u;

// 並びは crates/mix の global_data / palette_data:
//   先頭は地の色ごとに latent の対、続けてパレット枠ごとに顔料 i の [2i]=(c0..c3), [2i+1]=RGB 残差
//   pal = 0..MAX_LAYERS-1 は乾燥レイヤーのスロット別(乾かした瞬間に記録)、LIVE_PALETTE は湿レイヤー
@group(0) @binding(4) var<uniform> mix_data: array<vec4f, MIX_DATA_VEC4S>;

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

// 4顔料の濃度を被覆率に変換し、地の色(ground)と latent 空間で混合してから RGB へ戻す。
// pal = 使う顔料パレット枠
fn mix_color(conc_in: vec4f, ground: u32, pal: u32) -> vec3f {
    let conc = max(conc_in, vec4f(0.0));
    let total = conc.x + conc.y + conc.z + conc.w;
    // Beer-Lambert 風の飽和
    let cover = 1.0 - exp(-params.pigment_density * total);

    var z_mix = (1.0 - cover) * mix_data[2u * ground];
    var z_res = (1.0 - cover) * mix_data[2u * ground + 1u];
    if (total > 1e-6) {
        let w = conc * (cover / total);
        let pb = MIX_GLOBAL_VEC4S + pal * MIX_PIGMENT_VEC4S;
        for (var i = 0u; i < 4u; i++) {
            z_mix += w[i] * mix_data[pb + 2u * i];
            z_res += w[i] * mix_data[pb + 2u * i + 1u];
        }
    }
    return clamp(mixbox_eval(z_mix) + z_res.xyz, vec3f(0.0), vec3f(1.0));
}
