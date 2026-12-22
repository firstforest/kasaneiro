//! Kubelka-Munk 層合成の CPU 参照実装(note 03 §3 の式)。製品コードからは呼ばれず、実合成は display.wgsl。
//!
//! KM は層「間」の光学スタックだけに使い、層「内」の混色は mixbox(RGB の K,S で混ぜると黄+青が濁る)。
//! 単層 (R,T) の白地・黒地での見かけの反射率は `R_w = R + T²/(1−R)`, `R_b = R` なので、
//! `R = R_b`, `T² = (R_w − R_b)(1 − R_b)` と閉じた形で解け、sinh/cosh を経由しない。
//! この簡約が一般式(K,S → R,T)と一致することを下のテストで担保している。

/// |y| > 1 で定義。
pub fn acoth(y: f32) -> f32 {
    0.5 * ((y + 1.0) / (y - 1.0)).ln()
}

/// 白地 R_w / 黒地 R_b の発色から K・S を逆算(§5.1)。単位厚み(x=1)前提。
/// 0 < R_b < R_w < 1 を要求する(呼び出し側でクランプ済みとする)。
pub fn ks_from_rw_rb(rw: f32, rb: f32) -> (f32, f32) {
    let a = 0.5 * (rw + (rb - rw + 1.0) / rb);
    let b = (a * a - 1.0).max(0.0).sqrt();
    let s = (1.0 / b) * acoth((b * b - (a - rw) * (a - 1.0)) / (b * (1.0 - rw)));
    let k = s * (a - 1.0);
    (k, s)
}

/// 単層の反射率 R・透過率 T(§3)。
pub fn rt_from_ks(k: f32, s: f32, x: f32) -> (f32, f32) {
    let s = s.max(1e-4); // 純吸収体(S→0)は a=1+K/S が発散するので下限でクランプ
    let a = 1.0 + k / s;
    let b = (a * a - 1.0).max(0.0).sqrt();
    // b·S·x → 0(K→0 の純散乱体や x→0)では sinh/c が 0/0 になる。sinh(u) ≈ u・cosh(u) ≈ 1 の
    // 1次近似で b を約分した形を使う: R = Sx/(1 + a·Sx), T = 1/(1 + a·Sx)
    // (K=0 では a=1 で R = Sx/(1+Sx), T = 1/(1+Sx) の極限そのもの)
    if b * s * x < 1e-3 {
        let sx = s * x;
        let denom = 1.0 + a * sx;
        return (sx / denom, 1.0 / denom);
    }
    let arg = (b * s * x).min(20.0); // e^20 まで。これ以上は R が飽和するだけ
    let sh = arg.sinh();
    let ch = arg.cosh();
    let c = a * sh + b * ch;
    (sh / c, b / c)
}

/// Kubelka の合成式(§3)。上層 (r1,t1)・下層 (r2,t2) → 合成 (R,T)。
pub fn composite(r1: f32, t1: f32, r2: f32, t2: f32) -> (f32, f32) {
    let denom = 1.0 - r1 * r2;
    let r = r1 + t1 * t1 * r2 / denom;
    let t = t1 * t2 / denom;
    (r, t)
}

/// 合成式の R 部だけ。最下層が紙(不透明)なので合成後の透過率は不要。`t2_top` は透過率²。
pub fn composite_over(r_top: f32, t2_top: f32, r_below: f32) -> f32 {
    let denom = (1.0 - r_top * r_below).max(1e-4);
    r_top + t2_top * r_below / denom
}

/// 冒頭の簡約で (R_w, R_b) → (R, T²)。display.wgsl の KM 合成と同じ式。
pub fn layer_r_t2_from_backgrounds(rw: f32, rb: f32) -> (f32, f32) {
    let r = rb;
    let t2 = (rw - rb).max(0.0) * (1.0 - rb);
    (r, t2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// display.wgsl で sinh/cosh を使わず合成してよい根拠。
    #[test]
    fn reduction_matches_general() {
        for &k in &[0.02f32, 0.1, 0.5, 1.5] {
            for &s in &[0.05f32, 0.3, 1.0, 2.0] {
                let (r, t) = rt_from_ks(k, s, 1.0);
                let rw = composite_over(r, t * t, 1.0);
                let rb = composite_over(r, t * t, 0.0);
                let (r2, t2) = layer_r_t2_from_backgrounds(rw, rb);
                assert!((r2 - r).abs() < 1e-4, "R 不一致: {r2} != {r} (K={k} S={s})");
                assert!(
                    (t2 - t * t).abs() < 1e-4,
                    "T² 不一致: {t2} != {} (K={k} S={s})",
                    t * t
                );
            }
        }
    }

    #[test]
    fn rt_from_ks_zero_absorption() {
        for &s in &[0.05f32, 0.5, 2.0] {
            for &x in &[0.0f32, 0.5, 1.0, 3.0] {
                let (r, t) = rt_from_ks(0.0, s, x);
                let sx = s * x;
                assert!(r.is_finite() && t.is_finite(), "NaN/inf: S={s} x={x}");
                assert!((r - sx / (1.0 + sx)).abs() < 1e-6, "R: {r} (S={s} x={x})");
                assert!((t - 1.0 / (1.0 + sx)).abs() < 1e-6, "T: {t} (S={s} x={x})");
                // 吸収がないのでエネルギー保存 R + T = 1
                assert!((r + t - 1.0).abs() < 1e-5);
            }
            let (r0, t0) = rt_from_ks(0.0, s, 1.0);
            let (r1, t1) = rt_from_ks(1e-4, s, 1.0);
            assert!(
                (r1 - r0).abs() < 1e-3 && (t1 - t0).abs() < 1e-3,
                "K→0 で不連続 (S={s})"
            );
        }
    }

    #[test]
    fn ks_roundtrip() {
        for &(rw, rb) in &[(0.9f32, 0.1f32), (0.7, 0.3), (0.5, 0.05), (0.95, 0.6)] {
            let (k, s) = ks_from_rw_rb(rw, rb);
            let (r, t) = rt_from_ks(k, s, 1.0);
            let rw2 = composite_over(r, t * t, 1.0);
            let rb2 = composite_over(r, t * t, 0.0);
            assert!((rw2 - rw).abs() < 2e-3, "R_w 復元ずれ: {rw2} != {rw}");
            assert!((rb2 - rb).abs() < 2e-3, "R_b 復元ずれ: {rb2} != {rb}");
        }
    }

    #[test]
    fn transparent_layer_passes_through() {
        let (r, t2) = layer_r_t2_from_backgrounds(1.0, 0.0);
        assert!(r.abs() < 1e-6);
        assert!((t2 - 1.0).abs() < 1e-6);
        for &below in &[0.0f32, 0.3, 0.9] {
            assert!((composite_over(r, t2, below) - below).abs() < 1e-6);
        }
    }

    #[test]
    fn opaque_layer_hides_below() {
        let (r, t2) = layer_r_t2_from_backgrounds(0.3, 0.3);
        assert!((r - 0.3).abs() < 1e-6);
        assert!(t2.abs() < 1e-6);
        for &below in &[0.0f32, 0.5, 1.0] {
            assert!((composite_over(r, t2, below) - 0.3).abs() < 1e-6);
        }
    }

    #[test]
    fn glaze_shows_background() {
        let (r, t2) = layer_r_t2_from_backgrounds(0.6, 0.2); // 半透明
        let on_white = composite_over(r, t2, 0.95);
        let on_black = composite_over(r, t2, 0.02);
        assert!(
            on_white > on_black,
            "下地が透けていない: {on_white} <= {on_black}"
        );
        assert!((on_black - 0.2).abs() < 0.02);
    }

    #[test]
    fn composite_over_matches_general_r() {
        for &(r1, t1, r2) in &[(0.2, 0.7, 0.9), (0.5, 0.3, 0.1), (0.05, 0.95, 0.6)] {
            let (r, _) = composite(r1, t1, r2, 0.0);
            let r_over = composite_over(r1, t1 * t1, r2);
            assert!((r - r_over).abs() < 1e-6, "{r} != {r_over}");
        }
    }
}
