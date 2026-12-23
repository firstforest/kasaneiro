//! 演奏: 合図の列を、音階と拍に乗った音の列に変える。音の合成は synth が受け持つ。
//!
//! 時刻はサンプル数で数え、[`Band::advance`] で進める。

mod melody;
mod settings;

pub use settings::{
    BedLayer, Chord, DriftLayer, DriftLoop, Echo, HueTimbre, MelodyLayer, MusicSettings, Reverb,
    Timbre, TouchLayer,
};

use cue::{BrushTone, Cue, CueTool, DryAction};
use melody::{BAR, Motif, Rng, Walker};

/// 動きの合図がこの秒数途切れたら、終了の合図を取りこぼしたとみなして筆を上げる
const LOST_SECS: f64 = 0.5;
/// 1つの句の小節数。最後の小節は1音だけで休む
const PHRASE_BARS: u64 = 4;
/// この小節数ごとに新しい動機にする
const MOTIF_BARS: u64 = 8;
/// 句ごとの音の多さ
const DENSITY: [f32; 4] = [0.85, 1.0, 0.9, 0.65];
/// 旋律を鳴らす確率(拍の頭, 8分の裏, 16分の裏)
const CHANCE: [f32; 3] = [0.98, 0.85, 0.7];
/// 旋律の強さ(同上)
const ACCENT: [f32; 3] = [1.12, 0.95, 0.8];
/// 筆を下ろした音の直後は旋律を休み、二度打ちに聞こえないようにする
const AFTER_TOUCH_SECS: f64 = 0.2;
/// 描き終えてから土台が下がり始めるまでの小節数
const IDLE_WAIT_BARS: f64 = 2.0;
/// 耳に痛くなる高さを避け、これより上はオクターブ下げる(D6)
const TOP_PITCH: f32 = 86.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI ノート番号
    pub pitch: f32,
    pub amp: f32,
    /// -1(左)..1(右)
    pub pan: f32,
    pub secs: f32,
    /// 立ち上がり(秒)
    pub attack: f32,
    pub timbre: Timbre,
}

/// 鳴り続ける音の目標値。synth がなめらかに追う
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub volume: f32,
    /// 土台のいちばん下の音(MIDI ノート番号)
    pub bass: f32,
    /// 土台の和音(MIDI ノート番号)
    pub chord: [f32; 3],
    pub bed: f32,
    pub bed_cutoff: f32,
    pub reverb: f32,
    pub echo: f32,
    pub echo_feedback: f32,
    pub echo_secs: f32,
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
    /// 今の和音になってからの小節数
    chord_age: u32,
    rng: Rng,
    motif: Motif,
    walker: Walker,
    /// 今の句の並びが始まった小節
    phrase_start: u64,
    /// 描いていないサンプル数
    idle: f64,
    /// 旋律を休むサンプル数の残り
    hush: f64,
    stroke: Option<Stroke>,
    tone: BrushTone,
    /// 拍を待っている音
    waiting: Option<Note>,
    pending: Vec<Sound>,
    mix_dirty: bool,
    last_mix: Option<Mix>,
}

impl Band {
    pub fn new(settings: MusicSettings, sample_rate: u32) -> Self {
        let mut rng = Rng::new(0x5eed);
        Self {
            settings: settings.sanitized(),
            sample_rate: f64::from(sample_rate.max(1)),
            until_step: 0.0,
            step: 0,
            chord: 0,
            advance_chord: false,
            chord_age: 0,
            motif: Motif::new(&mut rng),
            rng,
            walker: Walker::new(),
            phrase_start: 0,
            idle: 0.0,
            hush: 0.0,
            stroke: None,
            tone: BrushTone::default(),
            waiting: None,
            pending: Vec::with_capacity(16),
            mix_dirty: true,
            last_mix: None,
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
                if self.idle > self.bar_len() {
                    self.phrase_start = self.step / BAR as u64;
                    self.motif = Motif::new(&mut self.rng);
                }
                self.idle = 0.0;
                let chord = self.chord();
                let degree = self.walker.land(self.height(y), &self.settings, &chord);
                let touch = self.settings.touch;
                if touch.on && !tool.removes() {
                    // 触れた瞬間の筆圧は 0 に近いので、音量に使わない
                    let note = self.note(degree, touch.volume, touch.secs, touch.attack, x, tool);
                    self.hush = AFTER_TOUCH_SECS * self.sample_rate;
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
        } else {
            self.idle += frames;
        }
        if std::mem::take(&mut self.mix_dirty) {
            self.push_mix(0, out);
        }
        out.extend(self.pending.drain(..).map(|sound| Event { at: 0, sound }));
        while self.until_step < frames {
            let at = self.until_step as u32;
            self.play_step(at, out);
            let swing = f64::from(self.settings.swing) * 2.0;
            let share = if self.step.is_multiple_of(2) {
                swing
            } else {
                2.0 - swing
            };
            self.step += 1;
            self.until_step += self.step_len() * share;
        }
        self.hush -= frames;
        self.until_step -= frames;
    }

    fn step_len(&self) -> f64 {
        self.sample_rate * 60.0 / f64::from(self.settings.bpm) / 4.0
    }

    fn bar_len(&self) -> f64 {
        self.step_len() * BAR as f64
    }

    fn push_mix(&mut self, at: u32, out: &mut Vec<Event>) {
        let mix = self.mix();
        if self.last_mix.replace(mix) != Some(mix) {
            out.push(Event {
                at,
                sound: Sound::Mix(mix),
            });
        }
    }

    fn play_step(&mut self, at: u32, out: &mut Vec<Event>) {
        let bar = self.step / BAR as u64;
        if self.step.is_multiple_of(BAR as u64) {
            self.start_bar(bar);
            self.push_mix(at, out);
        }
        let mut play = |note| {
            out.push(Event {
                at,
                sound: Sound::Note(note),
            });
        };
        if let Some(note) = self.waiting.take() {
            play(note);
        }
        if self.settings.drift.on && self.step.is_multiple_of(4) {
            let beat = self.step / 4;
            let drift = &self.settings.drift;
            for l in &drift.loops {
                // 周期の途中から始め、最初の拍に重ならないようにする
                if beat % u64::from(l.beats) == u64::from(l.beats / 2) {
                    play(Note {
                        pitch: self.settings.root + l.note,
                        amp: drift.volume,
                        pan: l.pan,
                        secs: drift.secs,
                        attack: drift.attack,
                        timbre: drift.timbre,
                    });
                }
            }
        }
        if let Some(note) = self.melody(bar) {
            play(note);
        }
    }

    fn start_bar(&mut self, bar: u64) {
        if self.step > 0 {
            self.chord_age += 1;
        }
        let auto = self.settings.chord_bars;
        if std::mem::take(&mut self.advance_chord) || (auto > 0 && self.chord_age >= auto) {
            self.chord = (self.chord + 1) % self.settings.chords.len();
            self.chord_age = 0;
        }
        let sung = bar - self.phrase_start;
        if sung > 0 && sung.is_multiple_of(MOTIF_BARS) {
            self.motif = Motif::new(&mut self.rng);
        }
    }

    fn melody(&mut self, bar: u64) -> Option<Note> {
        let s = self.stroke.as_ref()?;
        let (x, y, tool, pressure, speed) = (s.x, s.y, s.tool, s.pressure, s.speed);
        let m = &self.settings.melody;
        if !m.on || tool.removes() || self.hush > 0.0 {
            return None;
        }
        let step = (self.step % BAR as u64) as usize;
        let sung = bar - self.phrase_start;
        let place = sung % PHRASE_BARS;
        let chord = self.chord();
        let (volume, secs, attack) = (m.volume, m.secs, m.attack);
        let weight = match step {
            s if s.is_multiple_of(4) => 0,
            s if s.is_multiple_of(2) => 1,
            _ => 2,
        };
        let (degree, secs) = if place == PHRASE_BARS - 1 {
            if step != 0 {
                return None;
            }
            (self.walker.rest_on(&self.settings, &chord), secs * 1.6)
        } else {
            let rhythm = if speed > m.fast_speed {
                &m.fast
            } else if speed > m.normal_speed {
                &m.normal
            } else {
                &m.slow
            };
            let density = DENSITY[(sung / PHRASE_BARS) as usize % DENSITY.len()];
            if rhythm.as_bytes().get(step) != Some(&b'x')
                || !self.motif.sounds(step, CHANCE[weight] * density)
            {
                return None;
            }
            let target = self.height(y);
            let varied = place == PHRASE_BARS - 2;
            let degree =
                self.walker
                    .walk(target, &self.motif, step, varied, &self.settings, &chord);
            (degree, secs)
        };
        let human = 0.88 + 0.24 * self.rng.unit();
        let amp = volume * (0.25 + 0.75 * pressure) * ACCENT[weight] * human;
        Some(self.note(degree, amp, secs, attack, x, tool))
    }

    fn chord(&self) -> Chord {
        let c = &self.settings.chords;
        c[self.chord % c.len()]
    }

    /// 筆の高さが指す音階の段
    fn height(&self, y: f32) -> f32 {
        self.settings.touch.low + (1.0 - y) * self.settings.touch.range
    }

    fn note(&self, degree: i32, amp: f32, secs: f32, attack: f32, x: f32, tool: CueTool) -> Note {
        let color = self.tone.color.filter(|_| tool == CueTool::Paint);
        let mut pitch = self.settings.pitch(degree);
        while pitch > TOP_PITCH {
            pitch -= 12.0;
        }
        let mut timbre = self.settings.timbre(color);
        // 高い音ほど倍音が耳に痛い帯域へ入るので、変調を浅くする
        timbre.index *= (1.0 - (pitch - 62.0) / 40.0).clamp(0.4, 1.0);
        Note {
            pitch,
            amp,
            pan: (x * 2.0 - 1.0) * 0.8,
            secs,
            attack,
            timbre,
        }
    }

    fn mix(&self) -> Mix {
        let s = &self.settings;
        let chord = self.chord();
        let idle_bars = self.idle / self.bar_len() - IDLE_WAIT_BARS;
        let idle = (idle_bars as f32 / s.bed.idle_bars.max(0.01)).clamp(0.0, 1.0);
        let bright = self
            .tone
            .color
            .map_or(0.2, |c| c.v * c.v * (0.3 + 0.7 * c.s))
            * (1.0 - idle);
        // 周波数は比で聞こえるので、対数で間を取る
        let bed_cutoff = s.bed.dark_cutoff * (s.bed.bright_cutoff / s.bed.dark_cutoff).powf(bright);
        Mix {
            volume: s.volume,
            bass: s.root + chord.bass,
            chord: chord.upper.map(|n| s.root + n),
            bed: if s.bed.on {
                s.bed.volume * (1.0 + (s.bed.idle_level - 1.0) * idle)
            } else {
                0.0
            },
            bed_cutoff,
            reverb: s.reverb.dry + (s.reverb.wet - s.reverb.dry) * self.tone.water,
            echo: s.echo.volume,
            echo_feedback: s.echo.feedback,
            echo_secs: (self.step_len() * 3.0 / self.sample_rate) as f32,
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
            swing: 0.5,
            chord_bars: 0,
            ..Default::default()
        };
        s.drift.on = false;
        s.bed.idle_level = 1.0;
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
            let mut b = band(|s| s.melody.on = false);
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
            s.melody.on = false;
            s.touch.quantize = true;
        });
        play(&mut b, 5, None);
        b.cue(&begin(CueTool::Paint, 0.5));
        let n = notes(&play(&mut b, 30, None));
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].0, 12000 - 5 * BLOCK);
    }

    #[test]
    fn melody_gets_busier_with_speed_and_rests_in_the_fourth_bar() {
        // 60 BPM の1小節 = 400 ブロック
        let run = |speed| {
            let mut b = band(|s| s.touch.on = false);
            b.cue(&begin(CueTool::Paint, 0.5));
            notes(&play(&mut b, 1600, Some(moving(speed))))
        };
        let (slow, fast) = (run(0.0), run(1.0));
        assert!(slow.len() < fast.len(), "{} {}", slow.len(), fast.len());
        assert!(fast.len() < 3 * 8);
        assert!(fast.iter().all(|(at, _)| at % 12000 == 0));
        let last: Vec<_> = fast.iter().filter(|(at, _)| *at >= 1200 * BLOCK).collect();
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].0, 1200 * BLOCK);
    }

    #[test]
    fn the_motif_comes_back_in_the_second_bar() {
        let mut b = band(|s| s.touch.on = false);
        b.cue(&begin(CueTool::Paint, 0.5));
        let n = notes(&play(&mut b, 800, Some(moving(1.0))));
        let bar = |k: u32| -> Vec<(u32, f32)> {
            n.iter()
                .filter(|(at, _)| at / 192_000 == k)
                .map(|(at, n)| (at % 192_000, n.pitch))
                .collect()
        };
        assert!(bar(0).len() >= 3);
        assert_eq!(bar(0), bar(1));
    }

    #[test]
    fn every_note_stays_in_the_scale_and_strong_beats_in_the_chord() {
        let mut b = band(|s| s.chord_bars = 2);
        b.cue(&begin(CueTool::Paint, 0.3));
        let s = MusicSettings::default();
        let mut chord = None;
        for (at, sound) in play(&mut b, 8000, Some(moving(1.0))) {
            match sound {
                Sound::Mix(m) => chord = Some(m),
                Sound::Note(n) => {
                    let from_root = (n.pitch - s.root).rem_euclid(12.0);
                    assert!(s.scale.contains(&from_root));
                    assert!(n.pitch <= TOP_PITCH);
                    let m = chord.unwrap();
                    if at % 96000 == 0 {
                        assert!(
                            m.chord
                                .iter()
                                .chain([&m.bass])
                                .any(|c| (c - n.pitch).rem_euclid(12.0) == 0.0)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_touch_is_not_doubled_by_the_melody() {
        let mut b = band(|_| {});
        play(&mut b, 95, None);
        b.cue(&begin(CueTool::Paint, 0.5));
        let n = notes(&play(&mut b, 20, Some(moving(1.0))));
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn left_alone_the_bed_sinks_and_drifting_notes_go_on() {
        let mut b = band(|s| {
            s.drift.on = true;
            s.bed.idle_level = 0.5;
        });
        let ev = play(&mut b, 400 * 12, None);
        assert!(notes(&ev).len() > 10);
        let beds: Vec<f32> = ev
            .iter()
            .filter_map(|(_, s)| match s {
                Sound::Mix(m) => Some(m.bed),
                Sound::Note(_) => None,
            })
            .collect();
        assert!(beds.is_sorted_by(|a, b| a >= b));
        assert_eq!(*beds.last().unwrap(), beds[0] * 0.5);
    }

    #[test]
    fn chords_move_on_by_themselves() {
        let mut b = band(|s| s.chord_bars = 2);
        let mut chords: Vec<_> = play(&mut b, 400 * 4 + 1, None)
            .into_iter()
            .filter_map(|(at, s)| match s {
                Sound::Mix(m) => Some((at, m.chord)),
                Sound::Note(_) => None,
            })
            .collect();
        chords.dedup_by_key(|c| c.1);
        assert_eq!(
            chords.iter().map(|c| c.0).collect::<Vec<_>>(),
            [0, 800 * BLOCK, 1600 * BLOCK]
        );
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
    fn lost_end_cue_stops_the_melody() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 60, None);
        assert!(notes(&play(&mut b, 400, None)).is_empty());
    }
}
