//! 描く操作を追って、いつどの合図(`cue`)を送るかを決める。
//!
//! 時刻は持たず、経過時間は [`CueTracker::tick`] の引数で受ける。

mod ink;
mod tracker;

pub use ink::LayerInk;
pub use tracker::{Contact, CueTracker};

use brush::load::BrushLoad;
use cue::{BrushTone, CueTool, Hsv};
use lineart::LineLayer;
use pigment::Palette;
use tool::{Tool, WetTool};

/// 描かないツール(範囲選択)は None
pub fn cue_tool(tool: Tool) -> Option<CueTool> {
    Some(match tool {
        Tool::Wet(wet) => wet_tool(wet),
        Tool::Raster { eraser: true, .. } => CueTool::LineEraser,
        Tool::Raster { kind, .. } => match kind {
            LineLayer::Pencil => CueTool::Pencil,
            LineLayer::Pen => CueTool::Pen,
            LineLayer::Highlight => CueTool::Highlight,
        },
        Tool::Select { .. } => return None,
    })
}

fn wet_tool(tool: WetTool) -> CueTool {
    match tool {
        WetTool::Paint => CueTool::Paint,
        WetTool::Lift => CueTool::Lift,
        WetTool::Erase => CueTool::Erase,
        WetTool::Absorb => CueTool::Absorb,
    }
}

/// 穂先の様子
pub fn brush_tone(load: &BrushLoad, palette: &Palette) -> BrushTone {
    let tip = load.tip();
    BrushTone {
        color: mix::mix_rgb(palette, &tip.pigment).map(Hsv::from_rgb),
        water: tip.water.clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_only_brush_has_no_color() {
        let palette = Palette::default_palette();
        let tone = brush_tone(&BrushLoad::water_only(), &palette);
        assert_eq!(tone.color, None);
        assert_eq!(tone.water, 1.0);
        assert!(
            brush_tone(&BrushLoad::standard(1), &palette)
                .color
                .is_some()
        );
    }
}
