//! ツールの階層 enum。トップレベルの分岐 = 描画経路の分岐で、
//! [`SimParams::tool`](params::SimParams::tool) へ渡す値は [`WetTool::gpu_id`] だけが持つ。

use lineart::LineLayer;

mod state;
pub use state::{ActiveLayer, ToolState};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// 流体シミュ経由(splat バッファ → splat.wgsl)
    Wet(WetTool),
    /// 線画テクスチャ直描き(流体を通らない)。`eraser` は splat を減算に反転
    Raster { kind: LineLayer, eraser: bool },
    /// 線画レイヤーの範囲選択(選んだ範囲の拡大縮小・移動)。描かないので splat を出さない
    Select { kind: LineLayer },
}

impl Tool {
    pub fn wet(self) -> Option<WetTool> {
        match self {
            Tool::Wet(w) => Some(w),
            Tool::Raster { .. } | Tool::Select { .. } => None,
        }
    }
}

/// 流体シミュを通るブラシ。[`Self::gpu_id`] は splat.wgsl の分岐と対応。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WetTool {
    Paint,
    /// 再湿潤して沈着顔料を浮遊層へ戻す(削り)
    Lift,
    /// 湿レイヤーの水・顔料をゼロへ(完全消去)
    Erase,
    /// 乾いた筆(thirsty brush): 自由水と浮遊顔料だけを吸い取り、沈着顔料は残す
    Absorb,
}

impl WetTool {
    /// 順序 = ツールバーの並び
    pub const ALL: [WetTool; 4] = [
        WetTool::Paint,
        WetTool::Lift,
        WetTool::Erase,
        WetTool::Absorb,
    ];

    /// `SimParams::tool` へ書く値。WetTool だけが持つことで raster ツールを splat.wgsl へ流す誤りを防ぐ。
    pub fn gpu_id(self) -> u32 {
        match self {
            WetTool::Paint => 0,
            WetTool::Lift => 1,
            WetTool::Erase => 2,
            WetTool::Absorb => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WetTool::Paint => "塗る",
            WetTool::Lift => "削り",
            WetTool::Erase => "消す",
            WetTool::Absorb => "吸い取り",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            WetTool::Paint => "筆の水と顔料を置く",
            WetTool::Lift => "乾いた色を抜いて白に近づける",
            WetTool::Erase => "紙の白まで戻す",
            WetTool::Absorb => "乾く前の水と色を吸い取る",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_is_not_wet() {
        assert_eq!(Tool::Wet(WetTool::Paint).wet(), Some(WetTool::Paint));
        assert_eq!(
            Tool::Raster {
                kind: LineLayer::Pen,
                eraser: false
            }
            .wet(),
            None
        );
    }
}
