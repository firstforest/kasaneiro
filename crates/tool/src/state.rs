//! 描画先のレイヤーとツールの選択。レイヤーごとに使えるツールが決まっている。

use crate::{Tool, WetTool};
use lineart::LineLayer;
use params::SimParams;

/// 並びは合成順(上=手前)。乾燥レイヤーは選択できるが描けない
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActiveLayer {
    Highlight,
    /// 水の境界にもなる
    Pen,
    Pencil,
    Wet,
    /// 乾いた層の重なりの下から何番目か
    Dried(usize),
}

impl ActiveLayer {
    pub fn line(self) -> Option<LineLayer> {
        match self {
            ActiveLayer::Highlight => Some(LineLayer::Highlight),
            ActiveLayer::Pen => Some(LineLayer::Pen),
            ActiveLayer::Pencil => Some(LineLayer::Pencil),
            ActiveLayer::Wet | ActiveLayer::Dried(_) => None,
        }
    }
}

impl From<LineLayer> for ActiveLayer {
    fn from(layer: LineLayer) -> Self {
        match layer {
            LineLayer::Highlight => ActiveLayer::Highlight,
            LineLayer::Pen => ActiveLayer::Pen,
            LineLayer::Pencil => ActiveLayer::Pencil,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolState {
    active: ActiveLayer,
    tool: Tool,
    /// 水彩レイヤーへ戻ったときに復元する
    last_wet: WetTool,
    /// 線画レイヤーの消しゴム。範囲選択に切り替えている間も覚えておく
    eraser: bool,
    /// E キーを押している間の、離したとき戻す元ツール
    erase_hold: Option<Tool>,
}

impl Default for ToolState {
    fn default() -> Self {
        Self {
            active: ActiveLayer::Wet,
            tool: Tool::Wet(WetTool::Paint),
            last_wet: WetTool::Paint,
            eraser: false,
            erase_hold: None,
        }
    }
}

impl ToolState {
    pub fn active(&self) -> ActiveLayer {
        self.active
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 乾いた層を選んでいる間は描けない
    pub fn drawing_locked(&self) -> bool {
        matches!(self.active, ActiveLayer::Dried(_))
    }

    /// 線画テクスチャへ直接描くなら、その描画先
    pub fn line_target(&self) -> Option<LineLayer> {
        match self.tool {
            Tool::Raster { kind, .. } => Some(kind),
            Tool::Wet(_) | Tool::Select { .. } => None,
        }
    }

    /// 範囲選択ツールなら、その対象
    pub fn select_target(&self) -> Option<LineLayer> {
        match self.tool {
            Tool::Select { kind } => Some(kind),
            Tool::Wet(_) | Tool::Raster { .. } => None,
        }
    }

    pub fn edit_unless_destination_changes(&mut self, edit: impl FnOnce(&mut Self)) {
        let mut edited = self.clone();
        edit(&mut edited);
        let destination = |s: &Self| (s.active, s.select_target());
        if destination(&edited) == destination(self) {
            *self = edited;
        }
    }

    /// 描画先を選ぶ。水彩は最後に使っていたツールへ戻し、消しゴムは線画レイヤー間で引き継ぐ。
    /// E キーの一時消しゴムは元ツールへ戻してから切り替える
    pub fn select_layer(&mut self, layer: ActiveLayer) {
        if let Some(prev) = self.erase_hold.take() {
            self.tool = prev;
        }
        self.active = layer;
        // 消しゴムを引き継ぐのは、切り替える前が消しゴムの線画ツールのときだけ
        match layer {
            ActiveLayer::Wet => self.tool = Tool::Wet(self.last_wet),
            ActiveLayer::Dried(_) => {}
            line @ (ActiveLayer::Pencil | ActiveLayer::Pen | ActiveLayer::Highlight) => {
                let kind = line.line().expect("線画レイヤー");
                self.eraser = matches!(self.tool, Tool::Raster { eraser: true, .. });
                self.tool = Tool::Raster {
                    kind,
                    eraser: self.eraser,
                };
            }
        }
    }

    /// 乾いた層の a 番目と b 番目を入れ替えた。選んでいた層を追う
    pub fn dried_swapped(&mut self, a: usize, b: usize) {
        if self.active == ActiveLayer::Dried(a) {
            self.active = ActiveLayer::Dried(b);
        } else if self.active == ActiveLayer::Dried(b) {
            self.active = ActiveLayer::Dried(a);
        }
    }

    /// 下から n 枚を下地に統合した。残った層を選んでいれば詰めた位置へ追い、
    /// 選んでいた層が焼かれたら true(描画先を選び直す必要がある)
    pub fn dried_merged(&mut self, n: usize) -> bool {
        match self.active {
            ActiveLayer::Dried(i) if i < n => true,
            ActiveLayer::Dried(i) => {
                self.active = ActiveLayer::Dried(i - n);
                false
            }
            ActiveLayer::Wet | ActiveLayer::Pencil | ActiveLayer::Pen | ActiveLayer::Highlight => {
                false
            }
        }
    }

    /// 水彩レイヤーのツールを選ぶ
    pub fn select_wet(&mut self, tool: WetTool) {
        self.tool = Tool::Wet(tool);
        self.last_wet = tool;
    }

    /// 線画レイヤー `kind` の描く / 消す / 範囲選択を選ぶ
    pub fn select_line_mode(&mut self, kind: LineLayer, eraser: bool, selecting: bool) {
        self.eraser = eraser;
        self.tool = if selecting {
            Tool::Select { kind }
        } else {
            Tool::Raster { kind, eraser }
        };
    }

    /// 線画レイヤーで消しゴムを選んでいるか(範囲選択中も覚えている値)
    pub fn eraser(&self) -> bool {
        self.eraser
    }

    /// E キーを押している間だけ、そのレイヤーの消すツールにする。押していないときに呼ぶと元へ戻す
    pub fn hold_erase(&mut self, down: bool) {
        let erase = match (down, self.active) {
            (false, _) | (true, ActiveLayer::Dried(_)) => None,
            (true, ActiveLayer::Wet) => Some(Tool::Wet(WetTool::Erase)),
            (true, _) => match self.tool {
                Tool::Raster { kind, .. } => Some(Tool::Raster { kind, eraser: true }),
                other @ (Tool::Wet(_) | Tool::Select { .. }) => Some(other),
            },
        };
        match erase {
            Some(tool) => {
                self.erase_hold.get_or_insert(self.tool);
                self.tool = tool;
            }
            None => {
                if let Some(prev) = self.erase_hold.take() {
                    self.tool = prev;
                }
            }
        }
    }

    /// splat.wgsl / linesplat.wgsl の分岐に渡す値を書く(水彩は `tool`、線画は `line_mode` / `line_eraser`)
    pub fn write_params(&self, params: &mut SimParams) {
        match self.tool {
            Tool::Wet(w) => params.tool = w.gpu_id(),
            Tool::Raster { kind, eraser } => {
                params.line_mode = kind.line_mode();
                params.line_eraser = eraser as u32;
            }
            Tool::Select { kind } => {
                params.line_mode = kind.line_mode();
                params.line_eraser = self.eraser as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_that_changes_destination_is_dropped() {
        let mut s = ToolState::default();
        s.edit_unless_destination_changes(|t| t.select_layer(ActiveLayer::Pen));
        s.edit_unless_destination_changes(|t| t.select_layer(ActiveLayer::Dried(0)));
        assert_eq!(s, ToolState::default());
        s.edit_unless_destination_changes(|t| t.select_wet(WetTool::Lift));
        assert_eq!(s.tool(), Tool::Wet(WetTool::Lift));
        s.edit_unless_destination_changes(|t| t.hold_erase(true));
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));

        s.select_layer(ActiveLayer::Pen);
        let drawing = s.clone();
        s.edit_unless_destination_changes(|t| t.select_line_mode(LineLayer::Pen, false, true));
        assert_eq!(s, drawing);
        s.edit_unless_destination_changes(|t| t.select_line_mode(LineLayer::Pen, true, false));
        assert!(s.eraser());
    }

    #[test]
    fn dropped_erase_release_applies_later() {
        let mut s = ToolState::default();
        s.select_layer(ActiveLayer::Pen);
        s.select_line_mode(LineLayer::Pen, false, true);
        s.hold_erase(true);
        s.select_line_mode(LineLayer::Pen, false, false);
        s.edit_unless_destination_changes(|t| t.hold_erase(false));
        assert_eq!(s.line_target(), Some(LineLayer::Pen));
        s.hold_erase(false);
        assert_eq!(s.select_target(), Some(LineLayer::Pen));
    }

    #[test]
    fn layer_switch_restores_wet_tool_and_keeps_eraser() {
        let mut s = ToolState::default();
        s.select_wet(WetTool::Lift);
        s.select_layer(ActiveLayer::Pen);
        assert_eq!(
            s.tool(),
            Tool::Raster {
                kind: LineLayer::Pen,
                eraser: false
            }
        );
        s.select_line_mode(LineLayer::Pen, true, false);
        s.select_layer(ActiveLayer::Pencil);
        assert_eq!(
            s.tool(),
            Tool::Raster {
                kind: LineLayer::Pencil,
                eraser: true
            }
        );
        s.select_layer(ActiveLayer::Wet);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Lift));
        s.select_layer(ActiveLayer::Dried(0));
        assert!(s.drawing_locked());
    }

    #[test]
    fn erase_hold_returns_to_previous_tool() {
        let mut s = ToolState::default();
        s.hold_erase(true);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));
        s.hold_erase(true);
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));

        // 押したままレイヤーを変えると、元ツールへ戻してから切り替える
        s.select_layer(ActiveLayer::Pen);
        s.hold_erase(true);
        assert_eq!(
            s.tool(),
            Tool::Raster {
                kind: LineLayer::Pen,
                eraser: true
            }
        );
        s.select_layer(ActiveLayer::Wet);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
    }

    #[test]
    fn selection_remembers_eraser_in_params() {
        let mut s = ToolState::default();
        s.select_layer(ActiveLayer::Highlight);
        s.select_line_mode(LineLayer::Highlight, true, true);
        assert_eq!(s.select_target(), Some(LineLayer::Highlight));
        let mut p = SimParams::default();
        s.write_params(&mut p);
        assert_eq!((p.line_mode, p.line_eraser), (2, 1));
        s.select_layer(ActiveLayer::Wet);
        s.select_wet(WetTool::Absorb);
        s.write_params(&mut p);
        assert_eq!(p.tool, WetTool::Absorb.gpu_id());
    }
}
