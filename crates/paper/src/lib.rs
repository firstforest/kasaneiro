//! 紙ハイトフィールド(Curtis 1997 の紙モデル、h ∈ [0,1])と混ざりムラの場の生成。

/// [0,1)
fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32)
        .wrapping_mul(0x8da6_b343)
        .wrapping_add((y as u32).wrapping_mul(0xd816_3841))
        .wrapping_add(seed.wrapping_mul(0xcb1a_b31f));
    h ^= h >> 13;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let n00 = hash(ix, iy, seed);
    let n10 = hash(ix + 1, iy, seed);
    let n01 = hash(ix, iy + 1, seed);
    let n11 = hash(ix + 1, iy + 1, seed);
    let a = n00 + (n10 - n00) * sx;
    let b = n01 + (n11 - n01) * sx;
    a + (b - a) * sy
}

/// 行優先、[0,1]
pub fn generate(width: u32, height: u32, seed: u32) -> Vec<f32> {
    let mut heights = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32, y as f32);
            // 低周波 = 沈殿ムラ / 中周波 = 紙目 / 微細 = 細かなざらつき / 異方性 = 横方向の繊維ストリーク
            let low = value_noise(fx / 48.0, fy / 48.0, seed);
            let grain = value_noise(fx / 6.0, fy / 6.0, seed.wrapping_add(1));
            let micro = value_noise(fx / 2.2, fy / 2.2, seed.wrapping_add(3));
            let fiber = value_noise(fx / 24.0, fy / 3.0, seed.wrapping_add(2));
            let h = 0.34 * low + 0.26 * grain + 0.18 * micro + 0.22 * fiber;
            heights.push(h.clamp(0.0, 1.0));
        }
    }
    heights
}

/// Perlin 型、おおよそ [-0.5, 0.5]。値ノイズより格子の四角い形が出にくいので、強めて使う混ざりムラに使う
fn gradient_noise(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let (ix, iy) = (x0 as i32, y0 as i32);
    let dot = |gx: i32, gy: i32, dx: f32, dy: f32| {
        let a = hash(gx, gy, seed) * std::f32::consts::TAU;
        a.cos() * dx + a.sin() * dy
    };
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (sx, sy) = (fade(fx), fade(fy));
    let n00 = dot(ix, iy, fx, fy);
    let n10 = dot(ix + 1, iy, fx - 1.0, fy);
    let n01 = dot(ix, iy + 1, fx, fy - 1.0);
    let n11 = dot(ix + 1, iy + 1, fx - 1.0, fy - 1.0);
    let a = n00 + (n10 - n00) * sx;
    let b = n01 + (n11 - n01) * sx;
    a + (b - a) * sy
}

/// diffuse.wgsl の `mix_mottle` 用の場2枚(行優先、各 [0,1])。紙ハイトとは独立な seed から作る
pub fn generate_mottle(width: u32, height: u32, seed: u32) -> Vec<[f32; 2]> {
    // (周期 px, 重み, 回転角)
    const OCTAVES: [(f32, f32, f32); 3] = [(48.0, 0.55, 0.0), (21.0, 0.3, 0.9), (9.0, 0.15, 2.1)];
    let field = |fx: f32, fy: f32, s: u32| {
        let mut v = 0.0;
        for (k, &(period, weight, angle)) in OCTAVES.iter().enumerate() {
            let (sa, ca) = angle.sin_cos();
            let rx = (ca * fx - sa * fy) / period;
            let ry = (sa * fx + ca * fy) / period;
            v += weight * gradient_noise(rx, ry, s.wrapping_add(k as u32));
        }
        (0.5 + v).clamp(0.0, 1.0)
    };
    let mut out = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32, y as f32);
            out.push([
                field(fx, fy, seed.wrapping_add(10)),
                field(fx, fy, seed.wrapping_add(20)),
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_in_range_and_varied() {
        let h = generate(64, 64, 0);
        assert_eq!(h.len(), 64 * 64);
        let min = h.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = h.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!(min >= 0.0 && max <= 1.0, "値域外: min={min} max={max}");
        assert!(max - min > 0.2, "紙が平坦すぎます: min={min} max={max}");
    }

    #[test]
    fn deterministic_by_seed() {
        assert_eq!(generate(32, 32, 7), generate(32, 32, 7));
        assert_ne!(generate(32, 32, 7), generate(32, 32, 8));
    }

    #[test]
    fn mottle_fields_in_range_and_independent() {
        let m = generate_mottle(128, 128, 0);
        assert_eq!(m.len(), 128 * 128);
        assert!(
            m.iter()
                .all(|v| (0.0..=1.0).contains(&v[0]) && (0.0..=1.0).contains(&v[1]))
        );
        let diff = m.iter().map(|v| (v[0] - v[1]).abs()).sum::<f32>() / m.len() as f32;
        assert!(diff > 0.05, "2枚がほぼ同じ斑です: 平均差 {diff}");
    }

    /// ノイズはテクセル座標基準なので、正方形と共通する左上の範囲は同じ紙になる
    #[test]
    fn rectangular_matches_square_prefix() {
        let (w, h) = (48u32, 80u32);
        let rect = generate(w, h, 3);
        let square = generate(w, w, 3);
        assert_eq!(rect.len(), (w * h) as usize);
        assert_eq!(&rect[..(w * w) as usize], &square[..]);
        let mottle = generate_mottle(w, h, 3);
        assert_eq!(mottle.len(), (w * h) as usize);
        assert_eq!(&mottle[..(w * w) as usize], &generate_mottle(w, w, 3)[..]);
    }
}
