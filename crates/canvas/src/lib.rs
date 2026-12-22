//! キャンバスの寸法(シミュ格子とレンダ格子)と、選べる判の一覧。

use serde::{Deserialize, Serialize};

mod view;
pub use view::{MAX_ZOOM, ROTATE_STEP, View};

/// シミュ格子(水・顔料・紙・乾燥レイヤー。アプリ側の座標・Splat の位置と半径はすべてこの単位)と、
/// レンダ格子(線画・書き出しの解像度。シミュ格子を両軸同じ比で拡大したもの)の寸法
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasSpec {
    pub width: u32,
    pub height: u32,
    pub render_width: u32,
    pub render_height: u32,
}

/// キャンバス寸法(シミュ格子・レンダ格子とも)の上限
pub const CANVAS_MAX_SIDE: u32 = 8192;

impl CanvasSpec {
    pub const fn same_grid(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            render_width: width,
            render_height: height,
        }
    }

    pub const fn square(size: u32) -> Self {
        Self::same_grid(size, size)
    }

    /// - シミュ幅は 64 の倍数(シミュ解像度の rgba8 スナップショット・r32float 線画の読み戻し行
    ///   = 幅×4 バイトが copy の 256B 整列を満たす)、シミュ高さは 16 の倍数(アクティブタイルの格子)
    /// - レンダ幅は 64 の倍数(レンダ解像度の読み戻し行の整列)
    /// - レンダ格子はシミュ格子を両軸同じ比(1 以上)で拡大したもの
    /// - どの辺も [`CANVAS_MAX_SIDE`] 以下
    pub fn validate(&self) -> Result<(), String> {
        let Self {
            width,
            height,
            render_width,
            render_height,
        } = *self;
        let label = self.label();
        if width == 0 || height == 0 {
            return Err(format!("キャンバス寸法が 0 です({label})"));
        }
        if [width, height, render_width, render_height]
            .iter()
            .any(|&v| v > CANVAS_MAX_SIDE)
        {
            return Err(format!(
                "キャンバス寸法が上限 {CANVAS_MAX_SIDE} を超えています({label})"
            ));
        }
        if !width.is_multiple_of(64) || !height.is_multiple_of(16) {
            return Err(format!(
                "シミュ格子の幅は 64・高さは 16 の倍数に限ります({label})"
            ));
        }
        if !render_width.is_multiple_of(64) {
            return Err(format!("レンダ格子の幅は 64 の倍数に限ります({label})"));
        }
        if render_width < width || render_height < height {
            return Err(format!(
                "レンダ格子はシミュ格子以上の寸法に限ります({label})"
            ));
        }
        if u64::from(render_width) * u64::from(height)
            != u64::from(render_height) * u64::from(width)
        {
            return Err(format!(
                "レンダ格子とシミュ格子の縦横比が一致しません({label})"
            ));
        }
        Ok(())
    }

    pub fn texels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    pub fn render_texels(&self) -> usize {
        self.render_width as usize * self.render_height as usize
    }

    /// レンダ格子 ÷ シミュ格子(両軸で等しい)
    pub fn render_scale(&self) -> f32 {
        self.render_width as f32 / self.width as f32
    }

    pub fn label(&self) -> String {
        if self.render_width == self.width && self.render_height == self.height {
            format!("{}×{}", self.width, self.height)
        } else {
            format!(
                "{}×{} → {}×{}",
                self.width, self.height, self.render_width, self.render_height
            )
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CanvasPreset {
    pub name: &'static str,
    pub spec: CanvasSpec,
    /// 紙の判の横幅(mm)。書き出しの解像度(PNG の pHYs)をレンダ格子の幅 ÷ これで決める。
    /// 判に対応しない試行錯誤用の正方形は None
    pub paper_width_mm: Option<f32>,
}

/// A6 縦・A4 縦はレンダ格子が比 1.5 で、縦横比を 1:√2 に寄せている
pub const CANVAS_PRESETS: [CanvasPreset; 5] = [
    CanvasPreset {
        name: "正方形 512",
        spec: CanvasSpec::square(512),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "正方形 1024",
        spec: CanvasSpec::square(1024),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "正方形 2048",
        spec: CanvasSpec::square(2048),
        paper_width_mm: None,
    },
    CanvasPreset {
        name: "A6 縦",
        spec: CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        },
        paper_width_mm: Some(105.0),
    },
    CanvasPreset {
        name: "A4 縦",
        spec: CanvasSpec {
            width: 1664,
            height: 2352,
            render_width: 2496,
            render_height: 3528,
        },
        paper_width_mm: Some(210.0),
    },
];

/// 書き出し画像の 1 メートルあたりの画素数。判のある選択肢と一致しなければ None(解像度を書かない)
pub fn print_pixels_per_meter(spec: &CanvasSpec) -> Option<u32> {
    let preset = CANVAS_PRESETS.iter().find(|p| p.spec == *spec)?;
    let width_mm = preset.paper_width_mm?;
    Some((spec.render_width as f32 * 1000.0 / width_mm).round() as u32)
}

pub const DEFAULT_CANVAS: CanvasSpec = CANVAS_PRESETS[0].spec;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_presets_are_valid() {
        for preset in CANVAS_PRESETS {
            assert_eq!(preset.spec.validate(), Ok(()), "{}", preset.name);
        }
        assert_eq!(DEFAULT_CANVAS, CanvasSpec::square(512));
    }

    #[test]
    fn print_resolution_follows_paper_width() {
        let a4 = CANVAS_PRESETS.iter().find(|p| p.name == "A4 縦").unwrap();
        assert_eq!([a4.spec.render_width, a4.spec.render_height], [2496, 3528]);
        assert_eq!(a4.spec.render_scale(), 1.5);
        let ppm = print_pixels_per_meter(&a4.spec).unwrap();
        let dpi = ppm as f32 * 0.0254;
        assert!((301.0..303.0).contains(&dpi), "{dpi}");
        assert_eq!(print_pixels_per_meter(&CanvasSpec::square(512)), None);
        // 選択肢にない仕様(作品から読んだ寸法など)も書かない
        assert_eq!(
            print_pixels_per_meter(&CanvasSpec::same_grid(1664, 2352)),
            None
        );
    }

    #[test]
    fn canvas_spec_rejects_invalid() {
        let ok = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        assert_eq!(ok.validate(), Ok(()));
        assert_eq!(ok.render_scale(), 1.5);
        let bad = [
            CanvasSpec::same_grid(0, 512),
            CanvasSpec::same_grid(520, 512),
            CanvasSpec::same_grid(512, 520),
            CanvasSpec::same_grid(8256, 512),
            // レンダ幅が 64 の倍数でない
            CanvasSpec {
                render_width: 1184,
                render_height: 1184 * 1088 / 768,
                ..ok
            },
            // 縦横比が違う
            CanvasSpec {
                render_height: 1600,
                ..ok
            },
            // レンダ格子がシミュ格子より小さい
            CanvasSpec {
                render_width: 384,
                render_height: 544,
                ..ok
            },
        ];
        for spec in bad {
            assert!(spec.validate().is_err(), "{spec:?} を受け付けました");
        }
    }
}
