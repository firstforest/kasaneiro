//! 演奏: 合図の列を、音階と拍に乗った音の列に変える。音の合成は synth が受け持つ。
//!
//! 時刻はサンプル数で数え、[`Band::advance`] で進める。

mod settings;

pub use settings::{ArpLayer, BedLayer, HueTimbre, MusicSettings, Reverb, Timbre, TouchLayer};

use cue::{BrushTone, Cue, CueTool, DryAction};

/// 動きの合図がこの秒数途切れたら、終了の合図を取りこぼしたとみなして筆を上げる
const LOST_SECS: f64 = 0.5;
/// 1小節の16分音符の数
const BAR: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI ノート番号
    pub pitch: f32,
    pub amp: f32,
    /// -1(左)..1(右)
    pub pan: f32,
    pub secs: f32,
    pub timbre: Timbre,
}

/// 鳴り続ける音の目標値。synth がなめらかに追う
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub volume: f32,
    /// 土台の和音(MIDI ノート番号)
    pub chord: [f32; 4],
    pub bed: f32,
    pub bed_cutoff: f32,
    pub reverb: f32,
    /// 削っている間だけ Some
    pub muffle: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    Note(Note),
    Mix(Mix),
}

/// `at` はこの回の先頭からのサンプル数
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub at: u32,
    pub sound: Sound,
}

struct Stroke {
    tool: CueTool,
    x: f32,
    y: f32,
    pressure: f32,
    speed: f32,
    /// 最後の合図からのサンプル数
    silent: f64,
}

pub struct Band {
    settings: MusicSettings,
    sample_rate: f64,
    /// 次の16分音符までのサンプル数
    until_step: f64,
    step: u64,
    chord: usize,
    advance_chord: bool,
    stroke: Option<Stroke>,
    tone: BrushTone,
    /// 拍を待っている音
    waiting: Option<Note>,
    pending: Vec<Sound>,
    mix_dirty: bool,
}

impl Band {
    pub fn new(settings: MusicSettings, sample_rate: u32) -> Self {
        Self {
            settings: settings.sanitized(),
            sample_rate: f64::from(sample_rate.max(1)),
            until_step: 0.0,
            step: 0,
            chord: 0,
            advance_chord: false,
            stroke: None,
            tone: BrushTone::default(),
            waiting: None,
            pending: Vec::with_capacity(16),
            mix_dirty: true,
        }
    }

    /// 拍と和音の位置は保つ
    pub fn set_settings(&mut self, settings: MusicSettings) {
        self.settings = settings.sanitized();
        self.until_step = self.until_step.min(self.step_len());
        self.mix_dirty = true;
    }

    pub fn cue(&mut self, cue: &Cue) {
        match *cue {
            Cue::StrokeBegin {
                tool,
                x,
                y,
                pressure,
            } => {
                self.stroke = Some(Stroke {
                    tool,
                    x,
                    y,
                    pressure,
                    speed: 0.0,
                    silent: 0.0,
                });
                self.mix_dirty = true;
                let touch = self.settings.touch;
                if touch.on && !tool.removes() {
                    // 触れた瞬間の筆圧は 0 に近いので、音量に使わない
                    let degree = self.height(y);
                    let note = self.note(degree, touch.volume, touch.secs, x, tool);
                    if touch.quantize {
                        self.waiting = Some(note);
                    } else {
                        self.pending.push(Sound::Note(note));
                    }
                }
            }
            Cue::StrokeMove {
                x,
                y,
                pressure,
                speed,
            } => {
                if let Some(s) = &mut self.stroke {
                    (s.x, s.y, s.pressure, s.speed, s.silent) = (x, y, pressure, speed, 0.0);
                }
            }
            Cue::StrokeEnd { .. } => {
                self.stroke = None;
                self.mix_dirty = true;
            }
            Cue::Brush(tone) => {
                self.tone = tone;
                self.mix_dirty = true;
            }
            Cue::Dry { action } => {
                if action == DryAction::Bake {
                    self.advance_chord = true;
                }
            }
        }
    }

    /// `frames` サンプル進め、その間に鳴らす音を時刻順に `out` へ足す
    pub fn advance(&mut self, frames: u32, out: &mut Vec<Event>) {
        let frames = f64::from(frames);
        if let Some(s) = &mut self.stroke {
            s.silent += frames;
            if s.silent > LOST_SECS * self.sample_rate {
                self.stroke = None;
                self.mix_dirty = true;
            }
        }
        out.extend(self.pending.drain(..).map(|sound| Event { at: 0, sound }));
        if std::mem::take(&mut self.mix_dirty) {
            out.push(Event {
                at: 0,
                sound: Sound::Mix(self.mix()),
            });
        }
        while self.until_step < frames {
            let at = self.until_step as u32;
            self.play_step(at, out);
            self.step += 1;
            self.until_step += self.step_len();
        }
        self.until_step -= frames;
    }

    fn step_len(&self) -> f64 {
        self.sample_rate * 60.0 / f64::from(self.settings.bpm) / 4.0
    }

    fn play_step(&mut self, at: u32, out: &mut Vec<Event>) {
        if self.step.is_multiple_of(BAR) && std::mem::take(&mut self.advance_chord) {
            self.chord = (self.chord + 1) % self.settings.progression.len();
            out.push(Event {
                at,
                sound: Sound::Mix(self.mix()),
            });
        }
        if let Some(note) = self.waiting.take() {
            out.push(Event {
                at,
                sound: Sound::Note(note),
            });
        }
        let arp = &self.settings.arp;
        if arp.on
            && let Some(s) = &self.stroke
            && !s.tool.removes()
            && (self.step.is_multiple_of(2) || s.speed > arp.fast_speed)
        {
            let turn = arp.pattern[(self.step / 2) as usize % arp.pattern.len()];
            let degree = self.chord_root() + self.height(s.y) + turn;
            let amp = arp.volume * (0.2 + 0.8 * s.pressure);
            let note = self.note(degree, amp, arp.secs, s.x, s.tool);
            out.push(Event {
                at,
                sound: Sound::Note(note),
            });
        }
    }

    fn chord_root(&self) -> i32 {
        let p = &self.settings.progression;
        p[self.chord % p.len()]
    }

    fn height(&self, y: f32) -> i32 {
        ((1.0 - y) * self.settings.touch.range).round() as i32
    }

    fn note(&self, degree: i32, amp: f32, secs: f32, x: f32, tool: CueTool) -> Note {
        let color = self.tone.color.filter(|_| tool == CueTool::Paint);
        Note {
            pitch: self.settings.pitch(degree),
            amp,
            pan: (x * 2.0 - 1.0) * 0.8,
            secs,
            timbre: self.settings.timbre(color),
        }
    }

    fn mix(&self) -> Mix {
        let s = &self.settings;
        let root = self.chord_root();
        let bright = self
            .tone
            .color
            .map_or(0.2, |c| c.v * c.v * (0.3 + 0.7 * c.s));
        // 周波数は比で聞こえるので、対数で間を取る
        let bed_cutoff = s.bed.dark_cutoff * (s.bed.bright_cutoff / s.bed.dark_cutoff).powf(bright);
        Mix {
            volume: s.volume,
            chord: [
                s.pitch(root) - 12.0,
                s.pitch(root),
                s.pitch(root + 2),
                s.pitch(root + 4),
            ],
            bed: if s.bed.on { s.bed.volume } else { 0.0 },
            bed_cutoff,
            reverb: s.reverb.dry + (s.reverb.wet - s.reverb.dry) * self.tone.water,
            muffle: self
                .stroke
                .as_ref()
                .filter(|t| t.tool.removes())
                .map(|_| s.remove_cutoff),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48000;
    const BLOCK: u32 = 480;

    fn band(edit: impl FnOnce(&mut MusicSettings)) -> Band {
        let mut s = MusicSettings {
            bpm: 60.0,
            ..Default::default()
        };
        edit(&mut s);
        Band::new(s, SR)
    }

    fn begin(tool: CueTool, y: f32) -> Cue {
        Cue::StrokeBegin {
            tool,
            x: 0.5,
            y,
            pressure: 0.0,
        }
    }

    fn moving(speed: f32) -> Cue {
        Cue::StrokeMove {
            x: 0.5,
            y: 0.5,
            pressure: 0.5,
            speed,
        }
    }

    /// (通しのサンプル位置, 音)。`cue` はブロックごとに渡す合図
    fn play(band: &mut Band, blocks: u32, cue: Option<Cue>) -> Vec<(u32, Sound)> {
        let mut all = Vec::new();
        for b in 0..blocks {
            if let Some(c) = &cue {
                band.cue(c);
            }
            let mut out = Vec::new();
            band.advance(BLOCK, &mut out);
            assert!(out.iter().all(|e| e.at < BLOCK));
            all.extend(out.into_iter().map(|e| (b * BLOCK + e.at, e.sound)));
        }
        all
    }

    fn notes(events: &[(u32, Sound)]) -> Vec<(u32, Note)> {
        events
            .iter()
            .filter_map(|(at, s)| match s {
                Sound::Note(n) => Some((*at, *n)),
                Sound::Mix(_) => None,
            })
            .collect()
    }

    #[test]
    fn touch_sounds_at_once_and_higher_up_the_canvas_is_higher() {
        let first = |y| {
            let mut b = band(|s| s.arp.on = false);
            play(&mut b, 5, None);
            b.cue(&begin(CueTool::Paint, y));
            let n = notes(&play(&mut b, 1, None));
            assert_eq!(n[0].0, 0);
            assert!(n[0].1.amp > 0.0);
            n[0].1.pitch
        };
        assert!(first(0.0) > first(0.5) && first(0.5) > first(1.0));
    }

    #[test]
    fn quantized_touch_waits_for_the_next_sixteenth() {
        let mut b = band(|s| {
            s.arp.on = false;
            s.touch.quantize = true;
        });
        play(&mut b, 5, None);
        b.cue(&begin(CueTool::Paint, 0.5));
        let n = notes(&play(&mut b, 30, None));
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].0, 12000 - 5 * BLOCK);
    }

    #[test]
    fn arpeggio_keeps_the_beat_and_doubles_when_fast() {
        let run = |speed| {
            let mut b = band(|s| s.touch.on = false);
            b.cue(&begin(CueTool::Paint, 0.5));
            notes(&play(&mut b, 100, Some(moving(speed))))
        };
        let slow = run(0.0);
        assert_eq!(slow.len(), 2);
        assert_eq!(slow[1].0 - slow[0].0, 24000);
        assert_eq!(run(1.0).len(), 4);
    }

    #[test]
    fn every_note_stays_in_the_scale() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.3));
        let s = MusicSettings::default();
        for (_, n) in notes(&play(&mut b, 1000, Some(moving(1.0)))) {
            assert!(s.scale.contains(&(n.pitch - s.root).rem_euclid(12.0)));
        }
    }

    #[test]
    fn baking_moves_the_chord_only_at_the_bar() {
        let mut b = band(|_| {});
        let before = play(&mut b, 10, None);
        let Some((_, Sound::Mix(m0))) = before.first() else {
            panic!("最初に Mix が出る")
        };
        b.cue(&Cue::Dry {
            action: DryAction::Bake,
        });
        // 60 BPM の1小節 = 4秒 = 400 ブロック
        assert!(play(&mut b, 389, None).is_empty());
        let after = play(&mut b, 5, None);
        let [(_, Sound::Mix(m1))] = after[..] else {
            panic!("小節の頭で和音が替わる: {after:?}")
        };
        assert_ne!(m0.chord, m1.chord);
    }

    #[test]
    fn lifting_muffles_instead_of_playing() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Lift, 0.5));
        let ev = play(&mut b, 100, Some(moving(1.0)));
        assert!(notes(&ev).is_empty());
        assert!(matches!(
            ev[0].1,
            Sound::Mix(Mix {
                muffle: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn lost_end_cue_stops_the_arpeggio() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 60, None);
        assert!(notes(&play(&mut b, 400, None)).is_empty());
    }
}
