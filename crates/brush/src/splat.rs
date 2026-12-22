use bytemuck::{Pod, Zeroable};

/// WGSL 側の Splat と同レイアウト(32 バイト)。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Splat {
    /// テクセル座標
    pub pos: [f32; 2],
    /// ストローク方向の単位ベクトル(初速の向き。ストローク始点は 0)
    pub vel: [f32; 2],
    /// 筆圧(マウスは 1.0。ペンは egui Touch の force)
    pub pressure: f32,
    /// 置いたまま(feed)フラグ: 1 = 塗る筆を置いたまま動かない間に毎フレーム積む splat。
    /// 筆と紙の受け渡しは同じ式で、初速は与えず、色の溶かし戻しを弱める(splat.wgsl)
    pub feed: f32,
    /// 塗る筆の中身のうち、この splat を置く時点で残っている割合の予測(受け渡しの塊の頭の中身に対する比)。
    /// 乾いた紙に置いた場合 = 最も減った場合で見積もる(load::BrushFrame::drag)。塗る筆以外は使わない
    pub scale: f32,
    /// 受け渡しの塊の頭の印: 1 = この splat から新しい塊(GPU はその前までの受け渡しを穂先へ集計してから置く。
    /// BrushFrame::drag が付け、GpuCanvas::encode_frame が読む)。シェーダーは読まない
    pub chunk: f32,
}

impl Splat {
    pub fn new(pos: [f32; 2], vel: [f32; 2], pressure: f32) -> Self {
        Self {
            pos,
            vel,
            pressure,
            feed: 0.0,
            scale: 1.0,
            chunk: 0.0,
        }
    }

    pub fn feed_at(pos: [f32; 2], pressure: f32) -> Self {
        Self {
            feed: 1.0,
            ..Self::new(pos, [0.0, 0.0], pressure)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splat_layout() {
        assert_eq!(std::mem::size_of::<Splat>(), 32);
        assert_eq!(std::mem::offset_of!(Splat, scale), 24);
    }
}
