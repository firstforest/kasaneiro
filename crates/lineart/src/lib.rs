pub mod history;
pub mod select;
mod transform;

pub use history::{LineHistory, LineOp, LineSegment, LineStroke, RasterStroke, stroke_splats};
pub use select::Selection;
pub use transform::LineTransform;

/// 合成順は鉛筆 → ペン → ハイライト(上ほど手前)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineLayer {
    Pencil,
    Pen,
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

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// linesplat.wgsl の分岐に渡す `SimParams::line_mode`
    pub fn line_mode(self) -> u32 {
        self.index() as u32
    }
}
