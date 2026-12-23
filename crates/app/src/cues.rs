//! 描く操作を合図にして、かさねおと(音を鳴らす別のツール)へ送る。

use crate::PaintApp;
use brush::load::BrushLoad;
use canvas::CanvasSpec;
use cue::{BrushTone, Contact, CueTool, CueTracker, DryAction};
use cue_link::Sender;
use eframe::egui;
use pigment::Palette;
use replay::Player;
use tool::Tool;

/// 切っている間はどのメソッドも何もしない
pub(crate) struct CueOut {
    canvas: [u32; 2],
    link: Option<(CueTracker, Sender)>,
}

impl CueOut {
    pub fn new(canvas: CanvasSpec, on: bool) -> Self {
        let mut out = Self {
            canvas: [canvas.width, canvas.height],
            link: None,
        };
        if on && let Err(e) = out.set_on(true) {
            log::warn!("{e}");
        }
        out
    }

    pub fn on(&self) -> bool {
        self.link.is_some()
    }

    pub fn set_on(&mut self, on: bool) -> Result<(), String> {
        if on {
            let sender = Sender::new(cue_link::DEFAULT_PORT)?;
            self.link = Some((CueTracker::new(self.canvas), sender));
        } else {
            self.release();
            self.send(0.0);
            self.link = None;
        }
        Ok(())
    }

    pub fn set_canvas(&mut self, canvas: CanvasSpec) {
        self.canvas = [canvas.width, canvas.height];
        if let Some((tracker, _)) = &mut self.link {
            tracker.release();
            tracker.set_canvas(self.canvas);
        }
    }

    pub fn press(&mut self, tool: Tool, pos: [f32; 2], pressure: f32) {
        if let Some((tracker, _)) = &mut self.link
            && let Some(tool) = CueTool::of(tool)
        {
            tracker.press(tool, Contact { pos, pressure });
        }
    }

    pub fn moved(&mut self, pos: [f32; 2], pressure: f32) {
        if let Some((tracker, _)) = &mut self.link {
            tracker.moved(Contact { pos, pressure });
        }
    }

    pub fn release(&mut self) {
        if let Some((tracker, _)) = &mut self.link {
            tracker.release();
        }
    }

    pub fn tone(&mut self, load: &BrushLoad, palette: &Palette) {
        if let Some((tracker, _)) = &mut self.link {
            tracker.set_tone(BrushTone::of(load, palette));
        }
    }

    pub fn dry(&mut self, action: DryAction) {
        if let Some((tracker, _)) = &mut self.link {
            tracker.dry(action);
        }
    }

    /// 記録の再生を1刻み進めた直後に呼ぶ
    pub fn follow(&mut self, player: &Player, palette: &Palette) {
        if let Some((tracker, _)) = &mut self.link {
            for touch in player.touches() {
                tracker.follow(touch, || {
                    BrushTone::of(&player.brush_load().unwrap_or_default(), palette)
                });
            }
        }
    }

    /// フレームに1回呼び、たまった合図を送る
    pub fn send(&mut self, dt: f32) {
        if let Some((tracker, sender)) = &mut self.link {
            for cue in tracker.tick(dt) {
                sender.send(&cue);
            }
        }
    }
}

impl PaintApp {
    /// Web 版は UDP を送れないので出さない
    pub(crate) fn cue_toggle(&mut self, ui: &mut egui::Ui) {
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let mut on = self.cues.on();
        if ui
            .checkbox(&mut on, "🎵 かさねおとへ送る")
            .on_hover_text("描く操作と筆の色を、音を鳴らすツール「かさねおと」へ送る")
            .changed()
            && let Err(e) = self.cues.set_on(on)
        {
            self.status_msg = Some(e);
        }
    }
}
