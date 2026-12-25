//! 合図の語彙: 描く操作を音のツール(かさねおと)へ伝える形。描く側と鳴らす側の両方が使う。
//!
//! 音楽の都合(音階・拍・平滑化)は持たない。位置はキャンバスの左上を原点に 0..1。
//! いつ何を送るかは `cue-track` が決める。

use serde::{Deserialize, Serialize};

/// [`Cue::StrokeMove`] の speed = 1 とする速さ(キャンバスの幅 / 秒)
pub const FULL_SPEED: f32 = 1.5;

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
    /// 色や線を足さず、減らすツールか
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

/// 筆のいまの様子(穂先)
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrushTone {
    /// 顔料を含んでいなければ None
    pub color: Option<Hsv>,
    /// 水の量。1 = 満タン
    pub water: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DryAction {
    /// 乾かす(固定)
    Bake,
    /// にじみを止める
    Stop,
    /// 全体を濡らす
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
    /// 筆を置いたまま動かさない間も届く
    StrokeMove {
        x: f32,
        y: f32,
        pressure: f32,
        /// 0..1。1 = [`FULL_SPEED`] 以上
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
    /// 乾いた層の重なり。1枚ずつの様子は続けて `Layer` で届く
    Stack {
        count: u8,
        /// 下の層を焼き固めた下地がある
        base: bool,
    },
    Layer {
        /// 下から 0..count
        index: u8,
        /// 主な色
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
