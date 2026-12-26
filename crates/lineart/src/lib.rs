//! 線画レイヤー(下書き鉛筆・清書ペン・白ハイライト)と、その上の操作(多段 Undo/Redo の履歴・範囲の変形)。
//! ラスタ線画は流体シミュを通らない。

pub mod history;
pub mod select;
mod transform;

pub use history::{LineHistory, LineOp, LineSegment, LineStroke, RasterStroke, stroke_splats};
pub use select::Selection;
pub use transform::LineTransform;

/// 線画レイヤーの種類。合成順は鉛筆 → ペン → ハイライト(上ほど手前)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineLayer {
    /// 下書き鉛筆(グレー粒状線、紙目で濃度変調)
    Pencil,
    /// 清書ペン(濃色スムーズ線)。水の境界にもなる
    Pen,
    /// 不透明な白。流体は通らず、合成の最上段に重ねる
    Highlight,
}

impl LineLayer {
    pub const ALL: [LineLayer; 3] = [LineLayer::Pencil, LineLayer::Pen, LineLayer::Highlight];

    /// 線画テクスチャ・作品ファイル・履歴の起点の絵の並び
    pub fn index(self) -> usize {
        match self {
            LineLayer::Pencil => 0,
            LineLayer::Pen => 1,
            LineLayer::Highlight => 2,
        }
    }

    /// [`Self::index`] の逆
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// linesplat.wgsl の分岐に渡す `SimParams::line_mode`
    pub fn line_mode(self) -> u32 {
        self.index() as u32
    }
}
