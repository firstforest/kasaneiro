//! 描く操作を合図にして、かさねおと(音を鳴らす別のツール)へ送る。

use crate::PaintApp;
use brush::load::BrushLoad;
use canvas::CanvasSpec;
use cue::{BrushTone, Contact, CueTool, CueTracker, DryAction, LayerInk};
use cue_link::Sender;
use eframe::egui;
use layers::LayerStack;
use pigment::Palette;
use replay::Player;
use tool::Tool;

/// 層の色を覚えておくため、送らない間も操作は追い続ける
pub(crate) struct CueOut {
    tracker: CueTracker,
    sender: Option<Sender>,
}

impl CueOut {
    pub(crate) fn new(canvas: CanvasSpec, on: bool) -> Self {
        let mut out = Self {
            tracker: CueTracker::new([canvas.width, canvas.height]),
            sender: None,
        };
        if on && let Err(e) = out.set_on(true) {
            log::warn!("{e}");
        }
        out
    }

    pub(crate) fn on(&self) -> bool {
        self.sender.is_some()
    }

    pub(crate) fn set_on(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.sender = Some(Sender::new(cue_link::DEFAULT_PORT)?);
            self.tracker.resend();
        } else {
            self.release();
            self.send(0.0);
            self.sender = None;
        }
        Ok(())
    }

    pub(crate) fn set_canvas(&mut self, canvas: CanvasSpec) {
        self.tracker.release();
        self.tracker.set_canvas([canvas.width, canvas.height]);
        self.tracker.ink().forget();
    }

    pub(crate) fn press(&mut self, tool: Tool, pos: [f32; 2], pressure: f32) {
        if let Some(tool) = CueTool::of(tool) {
            self.tracker.press(tool, Contact { pos, pressure });
        }
    }

    pub(crate) fn moved(&mut self, pos: [f32; 2], pressure: f32) {
        self.tracker.moved(Contact { pos, pressure });
    }

    pub(crate) fn release(&mut self) {
        self.tracker.release();
    }

    pub(crate) fn tone(&mut self, load: &BrushLoad, palette: &Palette) {
        self.tracker.set_tone(BrushTone::of(load, palette));
    }

    pub(crate) fn dry(&mut self, action: DryAction) {
        self.tracker.dry(action);
    }

    pub(crate) fn ink(&mut self) -> &mut LayerInk {
        self.tracker.ink()
    }

    pub(crate) fn layers(&mut self, stack: &LayerStack) {
        self.tracker.set_stack(stack);
    }

    /// 記録の再生を1刻み進めた直後に呼ぶ
    pub(crate) fn follow(&mut self, player: &Player, palette: &Palette) {
        for touch in player.touches() {
            self.tracker.follow(touch, || {
                BrushTone::of(&player.brush_load().unwrap_or_default(), palette)
            });
        }
    }

    /// フレームに1回呼び、たまった合図を送る
    pub(crate) fn send(&mut self, dt: f32) {
        let cues = self.tracker.tick(dt);
        if let Some(sender) = &mut self.sender {
            for cue in cues {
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
            .on_hover_text(
                "描く操作・筆の色・乾いた層の重なりを、音を鳴らすツール「かさねおと」へ送る",
            )
            .changed()
            && let Err(e) = self.cues.set_on(on)
        {
            self.status_msg = Some(e);
        }
    }
}
