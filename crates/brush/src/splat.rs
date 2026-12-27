use bytemuck::{Pod, Zeroable};

/// WGSL 側の Splat と同レイアウト(32 バイト)
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Splat {
    pub pos: [f32; 2],
    /// ストローク方向の単位ベクトル(初速の向き。始点は 0)
    pub vel: [f32; 2],
    pub pressure: f32,
    /// 1 = 塗る筆を置いたまま動かない間に毎フレーム積む splat
    pub feed: f32,
    /// この splat を置く時点で穂先に残っている割合の予測(BrushFrame::drag が付ける)
    pub scale: f32,
    /// 1 = この splat から新しい受け渡しの塊(GpuCanvas::encode_frame が読む)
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

    pub fn starts_chunk(&self) -> bool {
        self.chunk > 0.5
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
