use crate::Studio;
use ::tool::ActiveLayer;
use layers::DriedLayer;
use lineart::LineLayer;
use params::SimParams;
use pigment::Palette;

impl Studio {
    pub fn dried_layers(&self) -> Vec<DriedLayer> {
        self.canvas.read().unwrap().layers().layers().to_vec()
    }

    pub fn dried_layer(&self, index: usize) -> Option<DriedLayer> {
        self.canvas.read().unwrap().layers().get(index).copied()
    }

    pub fn dried_layer_palette(&self, index: usize) -> Option<Palette> {
        let canvas = self.canvas.read().unwrap();
        canvas.layers().palette_of(index).cloned()
    }

    pub fn has_base(&self) -> bool {
        self.canvas.read().unwrap().layers().has_base()
    }

    pub fn clear_active_layer(&mut self) {
        self.unless_painting(|studio| {
            studio.confirm_selection();
            match studio.tools.active() {
                ActiveLayer::Wet => studio.clear_wet(),
                ActiveLayer::Pencil => studio.clear_line(LineLayer::Pencil, "下書き(鉛筆)"),
                ActiveLayer::Pen => studio.clear_line(LineLayer::Pen, "清書(ペン)"),
                ActiveLayer::Highlight => {
                    studio.clear_line(LineLayer::Highlight, "ハイライト(白)");
                }
                ActiveLayer::Dried(_) => {}
            }
        });
    }

    fn clear_wet(&mut self) {
        if !self.history.wet_filled() {
            return;
        }
        if self.change_picture(|c| {
            c.backup_wet();
            c.clear_wet();
            Ok(())
        }) {
            log::info!("水彩(乾く前)をクリア");
            self.cues.ink().clear_wet();
            self.history.wet_layer_cleared();
            self.report_status("水彩(乾く前)をクリアしました");
        }
    }

    fn clear_line(&mut self, target: LineLayer, name: &str) {
        if self.change_picture(|c| {
            c.clear_line(target);
            Ok(())
        }) {
            log::info!("{name}をクリア");
            self.history.line_cleared(target);
            self.report_status(format!("{name}をクリアしました"));
        }
    }

    pub fn set_pencil_rgb(&mut self, rgb: [u8; 3]) {
        self.change_pencil_look(|p| p.set_pencil_rgb(rgb));
    }

    pub fn reset_pencil_color(&mut self) {
        self.change_pencil_look(SimParams::reset_pencil_color);
    }

    pub fn set_pencil_opacity(&mut self, opacity: f32) {
        self.change_pencil_look(|p| {
            p.pencil_opacity = opacity.clamp(params::PENCIL_OPACITY_MIN, 1.0);
        });
    }

    fn change_pencil_look(&mut self, change: impl FnOnce(&mut SimParams)) {
        let before = self.params;
        change(&mut self.params);
        // 白紙の間に選んだだけで、未保存の印と自動バックアップを出さない
        if self.params != before && self.document.is_painted() {
            self.document.picture_changed();
        }
    }

    pub fn swap_dried_layers(&mut self, a: usize, b: usize) {
        self.unless_painting(|studio| {
            studio.change_picture(|c| {
                c.swap_layers(a, b);
                Ok(())
            });
            studio.tools.dried_swapped(a, b);
        });
    }

    pub fn set_dried_layer_visible(&mut self, index: usize, visible: bool) {
        self.unless_painting(|studio| {
            studio.change_picture(|c| {
                c.set_layer_visible(index, visible);
                Ok(())
            });
        });
    }

    pub fn set_dried_layer_density(&mut self, index: usize, density: f32) {
        self.unless_painting(|studio| {
            studio.change_picture(|c| {
                c.set_layer_density(index, density);
                Ok(())
            });
        });
    }

    /// 元に戻せない
    pub fn delete_dried_layer(&mut self, index: usize) {
        self.unless_painting(|studio| {
            let mut kept = studio.dried_slots();
            if studio.change_picture(|c| c.delete_dried_layer(index)) {
                kept.remove(index);
                studio.cues.ink().keep(&kept);
                log::info!("乾いた層 {index} を削除");
                studio.select_layer(ActiveLayer::Wet);
                studio.report_status("乾いた層を削除しました");
            }
        });
    }

    /// 元に戻せない
    pub fn merge_dried_layers(&mut self, count: usize) {
        self.unless_painting(|studio| {
            let slots = studio.dried_slots();
            if studio.change_picture(|c| c.merge_into_base(count)) {
                studio.cues.ink().keep(&slots[count..]);
                if studio.tools.dried_merged(count) {
                    studio.select_layer(ActiveLayer::Wet);
                }
                studio.report_status(format!("乾いた層 {count} 枚を下地に統合しました"));
            }
        });
    }

    fn dried_slots(&self) -> Vec<usize> {
        let layers = self.dried_layers();
        layers.iter().map(|l| l.slot as usize).collect()
    }

    pub(crate) fn leave_missing_layer(&mut self) {
        if let ActiveLayer::Dried(index) = self.tools.active()
            && self.dried_layer(index).is_none()
        {
            self.select_layer(ActiveLayer::Wet);
        }
    }
}
