use cue::Cue;
use music::{Band, Event, MusicSettings};
use std::sync::mpsc::Receiver;
use synth::Synth;

pub(crate) enum Message {
    Cue(Cue),
    Settings(Box<MusicSettings>),
}

/// 合図を受けて波形を作る。音声のスレッドで動く
pub(crate) struct Engine {
    inbox: Receiver<Message>,
    settings: MusicSettings,
    band: Band,
    synth: Synth,
    events: Vec<Event>,
}

impl Engine {
    pub(crate) fn new(settings: MusicSettings, inbox: Receiver<Message>) -> Self {
        const RATE: u32 = 48000;
        Self {
            inbox,
            band: Band::new(settings.clone(), RATE),
            synth: Synth::new(RATE),
            settings,
            events: Vec::with_capacity(256),
        }
    }

    /// 出力先のサンプリング周波数に合わせて作り直す。鳴らせない間にたまった合図は捨てる
    pub(crate) fn set_rate(&mut self, rate: u32) {
        while let Ok(message) = self.inbox.try_recv() {
            if let Message::Settings(settings) = message {
                self.settings = *settings;
            }
        }
        self.band = Band::new(self.settings.clone(), rate);
        self.synth = Synth::new(rate);
    }

    /// `out` は左右交互
    pub(crate) fn fill(&mut self, out: &mut [f32]) {
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Message::Cue(cue) => self.band.cue(&cue),
                Message::Settings(settings) => {
                    self.settings = *settings;
                    self.band.set_settings(self.settings.clone());
                }
            }
        }
        self.events.clear();
        self.band.advance(out.len() as u32 / 2, &mut self.events);
        self.synth.render(&self.events, out);
    }
}
