use lineart::LineLayer;

mod state;
pub use state::{ActiveLayer, ToolState};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Wet(WetTool),
    Raster { kind: LineLayer, eraser: bool },
    Select { kind: LineLayer },
    /// 囲んだ所に水を張る。水彩レイヤーの道具だが、筆では塗らないので [`WetTool`] に入れない
    Flood,
}

impl Tool {
    pub fn wet(self) -> Option<WetTool> {
        match self {
            Tool::Wet(w) => Some(w),
            Tool::Raster { .. } | Tool::Select { .. } | Tool::Flood => None,
        }
    }
}

/// [`Self::gpu_id`] は splat.wgsl の分岐と対応
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WetTool {
    Paint,
    Lift,
    Erase,
    Absorb,
}

impl WetTool {
    pub const ALL: [WetTool; 4] = [
        WetTool::Paint,
        WetTool::Lift,
        WetTool::Erase,
        WetTool::Absorb,
    ];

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
