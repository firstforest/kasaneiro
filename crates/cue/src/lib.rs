use serde::{Deserialize, Serialize};

pub const FULL_SPEED_CANVAS_WIDTHS_PER_SEC: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueTool {
    Paint,
    Lift,
    Erase,
    Absorb,
    Pencil,
    Pen,
    Highlight,
    LineEraser,
}

impl CueTool {
    pub fn removes(self) -> bool {
        matches!(
            self,
            Self::Lift | Self::Erase | Self::Absorb | Self::LineEraser
        )
    }
}

/// どれも 0..1。色相は環状(0 と 1 が同じ赤)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn from_rgb(rgb: [u8; 3]) -> Self {
        let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        Self {
            h: h / 6.0,
            s: if max > 0.0 { d / max } else { 0.0 },
            v: max,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrushTone {
    pub color: Option<Hsv>,
    pub water: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DryAction {
    Bake,
    Stop,
    Rewet,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Cue {
    StrokeBegin {
        tool: CueTool,
        x: f32,
        y: f32,
        pressure: f32,
    },
    StrokeMove {
        x: f32,
        y: f32,
        pressure: f32,
        /// 0..1。1 = [`FULL_SPEED_CANVAS_WIDTHS_PER_SEC`] 以上
        speed: f32,
    },
    StrokeEnd {
        secs: f32,
        /// 動いた距離(キャンバスの幅 = 1)
        distance: f32,
    },
    Brush(BrushTone),
    Dry {
        action: DryAction,
    },
    Stack {
        count: u8,
        base: bool,
    },
    Layer {
        /// 下から 0..count
        index: u8,
        color: Option<Hsv>,
        /// 濃度倍率。隠していれば 0
        strength: f32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_of_primaries() {
        let close = |rgb, h: f32| (Hsv::from_rgb(rgb).h - h).abs() < 1e-5;
        assert!(close([255, 0, 0], 0.0));
        assert!(close([0, 255, 0], 1.0 / 3.0));
        assert!(close([0, 0, 255], 2.0 / 3.0));
        let gray = Hsv::from_rgb([128; 3]);
        assert_eq!((gray.h, gray.s), (0.0, 0.0));
    }
}
