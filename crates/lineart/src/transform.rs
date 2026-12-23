use canvas::CanvasSpec;
use serde::{Deserialize, Serialize};

/// 線画の範囲の変形(拡大縮小・移動・回転): 矩形 `src` の中身を切り取り、矩形 `dst` へ引き伸ばして、
/// `dst` の中心まわりに `angle` だけ回して置く。矩形は [min_x, min_y, max_x, max_y](シミュのテクセル座標)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineTransform {
    pub src: [f32; 4],
    pub dst: [f32; 4],
    /// 回転角(ラジアン)。点 (x, y) を (x·cos − y·sin, x·sin + y·cos) へ写す向き
    /// (y が下向きの座標なので、画面では正が時計回り)
    pub angle: f32,
}

impl LineTransform {
    /// 移動だけ(大きさを変えない)とみなす大きさの差(レンダ格子の画素)
    const MOVE_EPS: f32 = 1e-3;

    /// レンダ格子の画素の座標に直した (src, dst)。src は画素の境界に丸め(切り口が画素に揃い、
    /// 動かさない変形が元の絵と一致する)、dst は丸めた src を同じ写像で写す。
    /// 大きさを変えない移動は移動量も画素の整数にして、線を補間でぼかさない
    pub fn pixel_rects(&self, spec: &CanvasSpec) -> ([f32; 4], [f32; 4]) {
        let scale = spec.render_scale();
        let raw_src = self.src.map(|v| v * scale);
        let raw_dst = self.dst.map(|v| v * scale);
        let src = raw_src.map(f32::round);
        let mut dst = [0.0; 4];
        for a in 0..2 {
            let (s0, s1, d0, d1) = (raw_src[a], raw_src[a + 2], raw_dst[a], raw_dst[a + 2]);
            if ((d1 - d0) - (s1 - s0)).abs() < Self::MOVE_EPS {
                let shift = (d0 - s0).round();
                dst[a] = src[a] + shift;
                dst[a + 2] = src[a + 2] + shift;
            } else {
                let k = (d1 - d0) / (s1 - s0);
                dst[a] = d0 + (src[a] - s0) * k;
                dst[a + 2] = d1 + (src[a + 2] - s1) * k;
            }
        }
        (src, dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_transform_pixel_rects() {
        let a6 = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        let src = [10.3, 20.2, 50.9, 61.1];
        let same = LineTransform {
            src,
            dst: src,
            angle: 0.0,
        };
        let (s, d) = same.pixel_rects(&a6);
        assert_eq!(s, [15.0, 30.0, 76.0, 92.0]);
        assert_eq!(s, d);

        let moved = LineTransform {
            src,
            dst: [13.5, 20.2, 54.1, 61.1],
            angle: 0.0,
        };
        let (s, d) = moved.pixel_rects(&a6);
        assert_eq!(d, [s[0] + 5.0, s[1], s[2] + 5.0, s[3]]);

        let half = LineTransform {
            src: [10.0, 20.0, 50.0, 60.0],
            dst: [10.0, 20.0, 30.0, 40.0],
            angle: 0.0,
        };
        let (s, d) = half.pixel_rects(&a6);
        assert_eq!(s, [15.0, 30.0, 75.0, 90.0]);
        assert_eq!(d, [15.0, 30.0, 45.0, 60.0]);
    }
}
