//! ツールの階層 enum。トップレベルの分岐 = 描画経路の分岐で、
//! [`SimParams::tool`](crate::sim::SimParams::tool) へ渡す値は [`WetTool::gpu_id`] だけが持つ。

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// 流体シミュ経由(splat バッファ → splat.wgsl)
    Wet(WetTool),
    /// 線画テクスチャ直描き(流体を通らない)。`eraser` は splat を減算に反転
    Raster { kind: RasterTool, eraser: bool },
    /// 線画レイヤーの範囲選択(選んだ範囲の拡大縮小・移動)。描かないので splat を出さない
    Select { kind: RasterTool },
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

    /// 左パネル幅で折り返さないよう全角 25〜30 字以内に収める
    pub fn short_hint(self) -> &'static str {
        match self {
            WetTool::Paint => "水と顔料を置いて描く基本のブラシ",
            WetTool::Lift => "濡らして押さえ、乾いた色を抜いて白に近づける",
            WetTool::Erase => "水・顔料を消して紙の白まで戻す完全消去",
            WetTool::Absorb => "乾いた筆で浮いた色水を吸い取る",
        }
    }
}

/// 線画テクスチャへ直接描くツール(流体を通らないので gpu_id を持たない)。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RasterTool {
    /// 下書き鉛筆(グレー粒状線、紙目で濃度変調)
    Pencil,
    /// 清書ペン(濃色スムーズ線、水の境界にもなる)
    Pen,
    /// 白ハイライト(不透明、最上段、流体なし)
    Highlight,
}

impl RasterTool {
    /// linesplat.wgsl の分岐に渡す `SimParams::line_mode`
    pub fn line_mode(self) -> u32 {
        match self {
            RasterTool::Pencil => 0,
            RasterTool::Pen => 1,
            RasterTool::Highlight => 2,
        }
    }
}

pub trait ToolInfo {
    fn label(&self) -> &'static str;
    fn hint(&self) -> &'static str;
}

impl ToolInfo for WetTool {
    fn label(&self) -> &'static str {
        match self {
            WetTool::Paint => "塗る",
            WetTool::Lift => "削り",
            WetTool::Erase => "消す",
            WetTool::Absorb => "吸い取り",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            WetTool::Paint => {
                "筆の中身(水と顔料)を置いて描く基本のブラシ。水だけの筆(洗う → 水)で塗ると、①広い領域を先に濡らす ②境界をなでて下の色を溶かし、ぼかす こともできる"
            }
            WetTool::Lift => {
                "濡らしてティッシュで押さえるように、乾いた色をその場から抜いて白に近づける削りツール。水で浮かせた色を水ごと吸い取る(リフト)。染みつきの強い顔料は残り、紙の凸部から先に剥がれる。色を周りへ馴染ませたいときは水だけの筆"
            }
            WetTool::Erase => "水・顔料をその場で消して紙の白まで戻す完全消去。",
            WetTool::Absorb => {
                "乾いた筆やスポンジのように、まだ乾いていない水と浮いている色を吸い取る。強く押すほど・なでるほど多く吸う。紙に沈着した色は残る(剥がしたいときは「削り」)。①にじみすぎた水たまりを回収 ②ハイライトの白抜き ③水際のエッジを整える"
            }
        }
    }
}

impl ToolInfo for RasterTool {
    fn label(&self) -> &'static str {
        match self {
            RasterTool::Pencil => "鉛筆",
            RasterTool::Pen => "ペン",
            RasterTool::Highlight => "ハイライト",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            RasterTool::Pencil => "下書き用のグレー粒状線(紙目で濃度変調、筆圧→濃さ)。",
            RasterTool::Pen => "清書用の濃色スムーズ線(筆圧→太さ)。水の境界にもなる。",
            RasterTool::Highlight => "不透明な白ブラシ(流体なし、最上段。筆圧→不透明度)。",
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
                kind: RasterTool::Pen,
                eraser: false
            }
            .wet(),
            None
        );
    }
}
