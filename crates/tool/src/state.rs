use crate::{Tool, WetTool};
use lineart::LineLayer;
use params::SimParams;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActiveLayer {
    Highlight,
    Pen,
    Pencil,
    Wet,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EraseHold {
    before: Tool,
    erasing: Tool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolState {
    active: ActiveLayer,
    tool: Tool,
    last_wet: WetTool,
    eraser: bool,
    erase_hold: Option<EraseHold>,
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

    pub fn drawing_locked(&self) -> bool {
        matches!(self.active, ActiveLayer::Dried(_))
    }

    pub fn line_target(&self) -> Option<LineLayer> {
        match self.tool {
            Tool::Raster { kind, .. } => Some(kind),
            Tool::Wet(_) | Tool::Select { .. } | Tool::Flood => None,
        }
    }

    pub fn select_target(&self) -> Option<LineLayer> {
        match self.tool {
            Tool::Select { kind } => Some(kind),
            Tool::Wet(_) | Tool::Raster { .. } | Tool::Flood => None,
        }
    }

    pub fn edit_unless_destination_changes(&mut self, edit: impl FnOnce(&mut Self)) {
        let mut edited = self.clone();
        edit(&mut edited);
        let destination = |s: &Self| (s.active, s.select_target(), s.tool == Tool::Flood);
        if destination(&edited) == destination(self) {
            *self = edited;
        }
    }

    pub fn select_layer(&mut self, layer: ActiveLayer) {
        if let Some(hold) = self.erase_hold.take() {
            self.tool = hold.before;
        }
        self.active = layer;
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

    pub fn dried_swapped(&mut self, a: usize, b: usize) {
        if self.active == ActiveLayer::Dried(a) {
            self.active = ActiveLayer::Dried(b);
        } else if self.active == ActiveLayer::Dried(b) {
            self.active = ActiveLayer::Dried(a);
        }
    }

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

    pub fn select_wet(&mut self, tool: WetTool) {
        self.tool = Tool::Wet(tool);
        self.last_wet = tool;
    }

    pub fn toggle_wet(&mut self, tool: WetTool) {
        self.select_wet(if self.tool == Tool::Wet(tool) {
            WetTool::Paint
        } else {
            tool
        });
    }

    pub fn toggle_flood(&mut self) {
        self.tool = match self.tool {
            Tool::Flood => Tool::Wet(WetTool::Paint),
            Tool::Wet(_) | Tool::Raster { .. } | Tool::Select { .. } => Tool::Flood,
        };
        self.last_wet = WetTool::Paint;
    }

    /// 水張りの間も、混色皿は筆で塗れる
    pub fn brush_tool(&self) -> Option<WetTool> {
        match self.tool {
            Tool::Wet(tool) => Some(tool),
            Tool::Flood => Some(self.last_wet),
            Tool::Raster { .. } | Tool::Select { .. } => None,
        }
    }

    pub fn select_line_mode(&mut self, kind: LineLayer, eraser: bool, selecting: bool) {
        self.eraser = eraser;
        self.tool = if selecting {
            Tool::Select { kind }
        } else {
            Tool::Raster { kind, eraser }
        };
    }

    pub fn eraser(&self) -> bool {
        self.eraser
    }

    /// 一時的な消しゴムの間に、ほかのツールが選ばれた
    pub fn switched_while_erasing(&self) -> bool {
        self.erase_hold
            .is_some_and(|hold| hold.erasing != self.tool)
    }

    pub fn hold_erase(&mut self, down: bool) {
        if self.switched_while_erasing() {
            self.erase_hold = None;
        }
        let erase = match (down, self.active) {
            (false, _) | (true, ActiveLayer::Dried(_)) => None,
            (true, ActiveLayer::Wet) => Some(Tool::Wet(WetTool::Erase)),
            (true, _) => match self.tool {
                Tool::Raster { kind, .. } => Some(Tool::Raster { kind, eraser: true }),
                other @ (Tool::Wet(_) | Tool::Select { .. } | Tool::Flood) => Some(other),
            },
        };
        match erase {
            Some(erasing) => {
                let before = self.erase_hold.map_or(self.tool, |hold| hold.before);
                self.erase_hold = Some(EraseHold { before, erasing });
                self.tool = erasing;
            }
            None => {
                if let Some(hold) = self.erase_hold.take() {
                    self.tool = hold.before;
                }
            }
        }
    }

    pub fn write_params(&self, params: &mut SimParams) {
        match self.tool {
            Tool::Wet(w) => params.tool = w.gpu_id(),
            Tool::Flood => params.tool = self.last_wet.gpu_id(),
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
    fn pressing_selected_wet_tool_goes_back_to_painting() {
        for tool in [WetTool::Lift, WetTool::Erase, WetTool::Absorb] {
            let mut s = ToolState::default();
            s.toggle_wet(tool);
            assert_eq!(s.tool(), Tool::Wet(tool));
            s.toggle_wet(tool);
            assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
            s.select_layer(ActiveLayer::Pen);
            s.select_layer(ActiveLayer::Wet);
            assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
        }
    }

    #[test]
    fn pressing_another_wet_tool_switches_to_it() {
        let mut s = ToolState::default();
        s.toggle_wet(WetTool::Lift);
        s.toggle_wet(WetTool::Erase);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));
    }

    #[test]
    fn flood_button_goes_back_to_painting() {
        let mut s = ToolState::default();
        s.select_wet(WetTool::Lift);
        s.toggle_flood();
        assert_eq!(
            (s.tool(), s.brush_tool()),
            (Tool::Flood, Some(WetTool::Paint))
        );
        s.hold_erase(true);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Flood);
        s.toggle_flood();
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
    }

    #[test]
    fn flood_cannot_start_during_stroke() {
        let mut s = ToolState::default();
        s.edit_unless_destination_changes(ToolState::toggle_flood);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));
    }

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
        s.toggle_flood();
        s.hold_erase(true);
        s.edit_unless_destination_changes(|t| t.hold_erase(false));
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Flood);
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
    fn tool_chosen_during_erase_hold_is_kept() {
        let mut s = ToolState::default();
        s.hold_erase(true);
        assert!(!s.switched_while_erasing());
        s.toggle_wet(WetTool::Lift);
        assert!(s.switched_while_erasing());
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Lift));
        assert!(!s.switched_while_erasing());
    }

    #[test]
    fn erase_hold_returns_to_previous_tool() {
        let mut s = ToolState::default();
        s.hold_erase(true);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Erase));
        s.hold_erase(true);
        s.hold_erase(false);
        assert_eq!(s.tool(), Tool::Wet(WetTool::Paint));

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
