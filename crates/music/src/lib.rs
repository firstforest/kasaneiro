//! 演奏: 合図の列を、音階と拍に乗った音の列に変える。音の合成は synth が受け持つ。
//!
//! 時刻はサンプル数で数え、[`Band::advance`] で進める。

mod melody;
mod settings;
mod weave;

pub use settings::{
    BedLayer, Chord, DriftLayer, DriftLoop, Echo, HueInstrument, HueTimbre, Instrument,
    MelodyLayer, MusicSettings, Reverb, Timbre, TouchLayer, WeaveLayer,
};

use cue::{BrushTone, Cue, CueTool, DryAction};
use melody::{ANSWER, BAR, BEAT, PART, QUESTION, Rng, Songbook, TUNE, chord_tone, nearest};
use weave::{Layer, PHRASE_BARS, Weave};

/// 動きの合図がこの秒数途切れたら、終了の合図を取りこぼしたとみなして筆を上げる
const LOST_SECS: f64 = 0.5;
/// これより遅い筆は止まっているとみなす
const STILL_SPEED: f32 = 0.02;
/// 描いていないままこの小節数が経つと、曲を閉じて最初の和音に留まる
const IDLE_WAIT_BARS: f64 = 2.0;
/// 土台が消えるのにかける小節数
const SILENCE_FADE_BARS: f64 = 8.0;

/// 盛り上がりが描く勢いに追いつく秒数と、描くのをやめて冷める秒数
const ENERGY_RISE_SECS: f64 = 4.0;
const ENERGY_FALL_SECS: f64 = 12.0;
/// 分散和音は、盛り上がりがここまで上がると加わり、下がりきるまで残る
const STRUM_IN: f32 = 0.55;
const STRUM_OUT: f32 = 0.4;
const STRUM_GAP_SECS: f64 = 0.045;

/// 旋律の強さ(拍の頭, 3つ目の8分, 2つ目の8分, 16分の裏)
const ACCENT: [f32; 4] = [1.12, 0.92, 0.8, 0.7];
/// 1オクターブ上がるごとに強くなる度合いと、4小節の句の真ん中へ向けたふくらみ(dB)
const HIGH_DB: f32 = 3.0;
const ARC_DB: f32 = 1.5;
/// 曲を閉じる小節の終わりで、刻みがここまで遅くなる
const CLOSING_SLOW: f64 = 0.15;
/// 筆を下ろした音の直後は旋律を休み、二度打ちに聞こえないようにする
const AFTER_TOUCH_SECS: f64 = 0.2;
/// 続けて下ろした筆の音は、この間隔までは小さく短くし、もっと詰まれば鳴らさない
const CROWDED_SECS: f64 = 0.4;
const TOO_CLOSE_SECS: f64 = 0.08;
/// 飾りの音の長さ
const CUT_SECS: f64 = 0.05;

/// 乾かしたときの上行を続けて鳴らさない小節数
const FLOURISH_REST_BARS: u64 = 4;
/// 全体を濡らした後、残響が深いままの小節数と深さ
const SOAK_BARS: f64 = 2.0;
const SOAK: f32 = 0.25;

/// 描いていない間、層の声はこの割合まで小さくなる
const WEAVE_IDLE: f32 = 0.6;
/// 声が増えたときに1声を控える度合い。0.5 で全体の大きさが変わらず、小さいほど層の数だけ厚くなる
const CROWD_EASE: f32 = 0.25;
/// 低音に重ねる5度の大きさ。下地があると厚くなる
const FIFTH: [f32; 2] = [0.35, 0.8];

/// 耳に痛くなる高さを避け、これより上はオクターブ下げる(D6)
const TOP_PITCH: f32 = 86.0;

/// 音の奥行き。手前ほど残響が浅く、鳴っている間は土台が少し引く
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Front,
    Middle,
    Back,
}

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
    pub instrument: Instrument,
    pub timbre: Timbre,
    pub place: Place,
}

/// 鳴り続ける音の目標値。synth がなめらかに追う
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub volume: f32,
    /// 土台のいちばん下の音(MIDI ノート番号)
    pub bass: f32,
    /// 低音に重ねる5度の大きさ
    pub fifth: f32,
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

#[derive(Clone, Copy)]
struct Hand {
    tool: CueTool,
    x: f32,
    y: f32,
    /// 筆圧をならしたもの。触れた瞬間と離す瞬間は 0 に近い
    pressure: f32,
    speed: f32,
}

/// 拍に合わせて8分音符で並べる3音
struct Flourish {
    degrees: [i32; 3],
    next: usize,
    /// 拍の頭まで待つ
    on_beat: bool,
}

#[expect(clippy::struct_excessive_bools)]
pub struct Band {
    settings: MusicSettings,
    sample_rate: f64,
    /// 次の16分音符までのサンプル数
    until_step: f64,
    step: u64,
    /// 今の小節
    bar: u64,
    /// 今の曲が始まった小節。節を飛ばすと 0 より前にもなる
    origin: i64,
    next_part: bool,
    rng: Rng,
    songs: Songbook,
    /// いまの句で旋律を移すオクターブ(音階の段)
    octave: i32,
    /// 最後に歌った音階の段
    last: i32,
    hand: Hand,
    down: bool,
    /// 最後の動きの合図からのサンプル数
    silent: f64,
    /// 最後に筆を下ろした音からのサンプル数
    since_touch: f64,
    /// 描いていないサンプル数
    idle: f64,
    /// 旋律を歌い続けるサンプル数の残り
    singing: f64,
    /// 歌い終わりの1音がまだ
    closing: bool,
    /// 旋律を休むサンプル数の残り
    hush: f64,
    /// 残響が深いサンプル数の残り
    soak: f64,
    /// 描く勢い。0..1
    energy: f32,
    /// 刻みの細かさ(slow, normal, fast)
    pace: usize,
    strumming: bool,
    flourish: Option<Flourish>,
    last_flourish: Option<u64>,
    weave: Weave,
    tone: BrushTone,
    /// 16分を待っている、筆を下ろした音
    waiting: Option<Note>,
    /// (あと何サンプルで鳴らすか, 音)
    later: Vec<(f64, Note)>,
    mix_dirty: bool,
    last_mix: Option<Mix>,
}

impl Band {
    pub fn new(settings: MusicSettings, sample_rate: u32) -> Self {
        Self {
            settings: settings.sanitized(),
            sample_rate: f64::from(sample_rate.max(1)),
            until_step: 0.0,
            step: 0,
            bar: 0,
            origin: 0,
            next_part: false,
            rng: Rng::new(0x5eed),
            songs: Songbook::new(0x50e6),
            octave: 0,
            last: 0,
            hand: Hand {
                tool: CueTool::Paint,
                x: 0.5,
                y: 0.5,
                pressure: 0.0,
                speed: 0.0,
            },
            down: false,
            silent: 0.0,
            since_touch: f64::MAX,
            idle: 0.0,
            singing: 0.0,
            closing: false,
            hush: 0.0,
            soak: 0.0,
            energy: 0.0,
            pace: 0,
            strumming: false,
            flourish: None,
            last_flourish: None,
            weave: Weave::default(),
            tone: BrushTone::default(),
            waiting: None,
            later: Vec::with_capacity(64),
            mix_dirty: true,
            last_mix: None,
        }
    }

    /// 拍と曲の位置は保つ
    pub fn set_settings(&mut self, settings: MusicSettings) {
        self.settings = settings.sanitized();
        self.until_step = self.until_step.min(self.step_len() * 2.0);
        self.songs.forget();
        self.mix_dirty = true;
    }

    pub fn cue(&mut self, cue: &Cue) {
        match *cue {
            Cue::StrokeBegin { tool, x, y, .. } => self.begin(tool, x, y),
            Cue::StrokeMove {
                x,
                y,
                pressure,
                speed,
            } => {
                if self.down {
                    let h = &mut self.hand;
                    h.pressure += (pressure - h.pressure) * 0.3;
                    h.speed += (speed - h.speed) * 0.3;
                    (h.x, h.y) = (x, y);
                    self.silent = 0.0;
                    if speed > STILL_SPEED && !h.tool.removes() {
                        self.sing();
                    }
                }
            }
            Cue::StrokeEnd { .. } => self.lift(),
            Cue::Brush(tone) => {
                self.tone = tone;
                self.mix_dirty = true;
            }
            Cue::Dry { action } => self.dry(action),
            Cue::Stack { count, base } => {
                self.weave.set_stack(usize::from(count), base);
                self.mix_dirty = true;
            }
            Cue::Layer {
                index,
                color,
                strength,
            } => {
                let strength = strength.clamp(0.0, 2.0);
                self.weave
                    .set_layer(usize::from(index), Layer { color, strength });
            }
        }
    }

    fn begin(&mut self, tool: CueTool, x: f32, y: f32) {
        self.wake();
        self.down = true;
        self.silent = 0.0;
        self.mix_dirty = true;
        self.hand = Hand {
            tool,
            x,
            y,
            pressure: self.hand.pressure.max(0.4),
            speed: self.hand.speed,
        };
        let touch = self.settings.touch;
        let gap = self.since_touch / self.sample_rate;
        if touch.on && gap < TOO_CLOSE_SECS {
            return;
        }
        self.since_touch = 0.0;
        let chord = self.chord();
        if tool.removes() {
            if touch.on {
                let low = nearest(0, &self.settings, |_, n| chord.contains(n));
                let note = self.touch_note(low, 0.5, touch.secs);
                self.play(note);
            }
            return;
        }
        if self.singing <= 0.0 {
            self.settle();
        }
        self.sing();
        let crowded = gap < CROWDED_SECS;
        // 続けざまなら、直前と同じ音を避ける
        let avoid = crowded.then_some(self.last);
        let degree = chord_tone(self.height(), avoid, &self.settings, &chord);
        self.last = degree;
        if touch.on {
            let note = if crowded {
                self.touch_note(degree, 0.6, touch.secs.min(0.9))
            } else {
                self.touch_note(degree, 1.0, touch.secs)
            };
            self.hush = AFTER_TOUCH_SECS * self.sample_rate;
            if touch.quantize {
                self.waiting = Some(note);
            } else {
                self.play(note);
            }
        }
    }

    fn lift(&mut self) {
        self.down = false;
        self.mix_dirty = true;
    }

    /// 休んでいたら、新しい曲を今の小節から始める
    fn wake(&mut self) {
        if self.resting() {
            self.origin = self.bar as i64;
            self.songs.next_song();
            self.next_part = false;
        }
        self.idle = 0.0;
    }

    /// 歌う高さを、今の筆の高さに合わせる
    fn settle(&mut self) {
        let (part, _) = melody::place(self.tune_bar());
        self.octave = melody::octave(self.height(), part, &self.settings);
    }

    fn sing(&mut self) {
        self.singing = f64::from(self.settings.melody.tail_secs) * self.sample_rate;
        self.closing = true;
    }

    /// すぐに1音で応え、拍に合わせて句を続ける
    fn dry(&mut self, action: DryAction) {
        self.wake();
        self.mix_dirty = true;
        self.next_part |= action == DryAction::Bake;
        if action == DryAction::Rewet {
            self.soak = SOAK_BARS * self.bar_len();
        }
        if !self.settings.touch.on {
            return;
        }
        let chord = self.chord();
        let s = &self.settings;
        let up = |from: i32| {
            (from + 1..from + 16)
                .find(|d| chord.contains(s.pitch(*d) - s.root))
                .unwrap_or(from)
        };
        let low = nearest(s.touch.low as i32 + 2, s, |_, n| chord.contains(n));
        let mut stairs = [low; 4];
        for i in 1..stairs.len() {
            stairs[i] = up(stairs[i - 1]);
        }
        let [_, second, third, fourth] = stairs;
        let secs = s.touch.secs;
        match action {
            DryAction::Bake => {
                self.play(self.touch_note(low, 0.7, secs));
                if self
                    .last_flourish
                    .is_none_or(|at| self.bar >= at + FLOURISH_REST_BARS)
                {
                    self.last_flourish = Some(self.bar);
                    self.flourish = Some(Flourish {
                        degrees: [second, third, fourth],
                        next: 0,
                        on_beat: true,
                    });
                }
            }
            DryAction::Stop => {
                self.play(self.touch_note(third, 0.6, secs));
                self.flourish = Some(Flourish {
                    degrees: [second, low, low],
                    next: 0,
                    on_beat: false,
                });
            }
            DryAction::Rewet => self.play(self.touch_note(second, 0.6, secs)),
        }
    }

    /// `frames` サンプル進め、その間に鳴らす音を時刻順に `out` へ足す
    pub fn advance(&mut self, frames: u32, out: &mut Vec<Event>) {
        let frames = f64::from(frames);
        if self.down {
            self.silent += frames;
            if self.silent > LOST_SECS * self.sample_rate {
                self.lift();
            }
        } else {
            self.idle += frames;
        }
        self.warm(frames);
        if std::mem::take(&mut self.mix_dirty) {
            self.push_mix(0, out);
        }
        while self.until_step < frames {
            let at = self.until_step;
            self.play_step(at, out);
            let lilt = self.settings.lilt;
            let eighth = self.step as usize / 2 % 3;
            let share = lilt[eighth] / lilt.iter().sum::<f32>() * 3.0;
            let slow = if self.singing > 0.0 && self.tune_bar() == TUNE - 1 {
                1.0 + CLOSING_SLOW * (self.step % BAR as u64) as f64 / BAR as f64
            } else {
                1.0
            };
            self.step += 1;
            self.until_step += self.step_len() * f64::from(share) * slow;
        }
        self.until_step -= frames;
        self.later.retain_mut(|(wait, note)| {
            let due = *wait < frames;
            if due {
                out.push(Event {
                    at: *wait as u32,
                    sound: Sound::Note(*note),
                });
            }
            *wait -= frames;
            !due
        });
        // 同じ時刻では、和音を替えてから音を鳴らす
        out.sort_unstable_by_key(|e| (e.at, matches!(e.sound, Sound::Note(_))));
        self.since_touch += frames;
        self.singing -= frames;
        self.hush -= frames;
        self.soak -= frames;
    }

    fn warm(&mut self, frames: f64) {
        let h = self.hand;
        let target = if self.down {
            let quick = h.speed / self.settings.melody.fast_speed.max(0.01);
            0.35 + 0.45 * quick.min(1.0) + 0.2 * h.pressure
        } else {
            0.0
        };
        let secs = if target > self.energy {
            ENERGY_RISE_SECS
        } else if self.down {
            return;
        } else {
            ENERGY_FALL_SECS
        };
        let rate = 1.0 - (-frames / (secs * self.sample_rate)).exp();
        self.energy += (target - self.energy) * rate as f32;
    }

    fn step_len(&self) -> f64 {
        self.sample_rate * 60.0 / f64::from(self.settings.bpm) / 4.0
    }

    fn bar_len(&self) -> f64 {
        self.step_len() * BAR as f64
    }

    fn resting(&self) -> bool {
        self.idle > IDLE_WAIT_BARS * self.bar_len()
    }

    /// 曲の中の何小節目か
    fn tune_bar(&self) -> usize {
        (self.bar as i64 - self.origin).rem_euclid(TUNE as i64) as usize
    }

    fn chord(&self) -> Chord {
        let (part, place) = melody::place(if self.resting() { 0 } else { self.tune_bar() });
        self.settings.chord(part, place)
    }

    /// 筆の高さが指す音階の段
    fn height(&self) -> f32 {
        self.settings.touch.low + (1.0 - self.hand.y) * self.settings.touch.range
    }

    fn play(&mut self, note: Note) {
        self.play_after(0.0, note);
    }

    /// 音声のスレッドでメモリを確保しないよう、あふれた分は捨てる
    fn play_after(&mut self, wait: f64, note: Note) {
        if self.later.len() < self.later.capacity() {
            self.later.push((wait, note));
        }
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

    fn play_step(&mut self, at: f64, out: &mut Vec<Event>) {
        let step = (self.step % BAR as u64) as usize;
        if step == 0 {
            self.start_bar();
            self.push_mix(at as u32, out);
        }
        if step.is_multiple_of(BEAT) {
            self.pace = self.next_pace();
        }
        if let Some(note) = self.waiting.take() {
            self.play_after(at, note);
        }
        self.drift(at);
        self.weave(at, step);
        if self.play_flourish(at, step) {
            return;
        }
        self.strum(at, step);
        self.melody(at, step);
    }

    fn start_bar(&mut self) {
        self.bar = self.step / BAR as u64;
        if std::mem::take(&mut self.next_part) {
            // 直前の小節の続きではなく、次の節の頭をここに合わせる
            let before = (self.bar as i64 - 1 - self.origin).rem_euclid(TUNE as i64) as usize;
            self.origin = self.bar as i64 - melody::next_part(before) as i64;
        }
        if self.tune_bar() == 0 && self.bar > 0 {
            self.songs.next_song();
        }
        if self.tune_bar().is_multiple_of(PART / 2) {
            self.settle();
        }
        self.strumming = self.energy > if self.strumming { STRUM_OUT } else { STRUM_IN };
    }

    /// 境目の近くで行き来しないよう、遅い側へは余分に下がってから戻る
    fn next_pace(&self) -> usize {
        let m = &self.settings.melody;
        let over = |pace: usize, edge: f32| {
            self.hand.speed > if self.pace >= pace { edge * 0.7 } else { edge }
        };
        if over(2, m.fast_speed) {
            2
        } else {
            usize::from(over(1, m.normal_speed))
        }
    }

    fn drift(&mut self, at: f64) {
        if !self.settings.drift.on || !self.step.is_multiple_of(BEAT as u64) {
            return;
        }
        let beat = self.step / BEAT as u64;
        for i in 0..self.settings.drift.loops.len() {
            let drift = &self.settings.drift;
            let l = drift.loops[i];
            // 周期の途中から始め、最初の拍に重ならないようにする
            if beat % u64::from(l.beats) == u64::from(l.beats / 2) {
                let note = Note {
                    pitch: self.settings.root + l.note,
                    amp: drift.volume,
                    pan: l.pan,
                    secs: drift.secs,
                    attack: drift.attack,
                    instrument: drift.instrument,
                    timbre: drift.timbre,
                    place: Place::Back,
                };
                self.play_after(at, note);
            }
        }
    }

    fn weave(&mut self, at: f64, step: usize) {
        if !self.settings.weave.on || !step.is_multiple_of(2) {
            return;
        }
        let chord = self.chord();
        if step == 0
            && let Some(i) = self.weave.take_newcomer()
        {
            let degree = self.weave.introduce(i, &self.settings, &chord);
            let mut note = self.layer_note(i, degree);
            note.amp *= 1.3;
            self.play_after(at, note);
            return;
        }
        let bar = (self.bar as i64 - self.origin).rem_euclid(i64::MAX) as u64;
        let phrase = bar / PHRASE_BARS as u64;
        let eighth = (bar as usize % PHRASE_BARS * BAR + step) / 2;
        // 土台まで消えた後は1声だけ残す
        let together = if self.gone() > 0.0 {
            1
        } else {
            self.settings.weave.together
        };
        // 山場の曲では声を1つ足す
        let together = together + usize::from(self.songs.at_peak());
        for i in 0..weave::MAX_VOICES {
            if self.weave.sings(i, phrase, together)
                && let Some(degree) = self.weave.sing(i, eighth, &self.settings, &chord)
            {
                self.play_after(at, self.layer_note(i, degree));
            }
        }
    }

    fn layer_note(&self, index: usize, degree: i32) -> Note {
        let w = &self.settings.weave;
        let layer = self.weave.layer(index);
        let (instrument, level) = w.instrument(layer.color);
        let crowd = self.weave.singing(w.together).max(1) as f32;
        let quiet = 1.0 + (WEAVE_IDLE - 1.0) * self.sinking();
        let mut note = self.note(
            degree,
            w.volume * level * layer.strength.min(1.5) * quiet / crowd.powf(CROWD_EASE),
            w.secs * (1.0 - 0.07 * index as f32),
            match instrument {
                Instrument::Harp => 0.004,
                Instrument::Bell => 0.03,
                Instrument::Whistle => 0.15,
            },
            instrument,
        );
        note.timbre = self.settings.timbre(layer.color);
        note.place = Place::Middle;
        // 下から左右へ交互に広げる
        let side = if index.is_multiple_of(2) { -1.0 } else { 1.0 };
        note.pan = side * (0.2 + 0.07 * index as f32);
        note
    }

    /// 鳴らしている間は true。その間は旋律を休む
    fn play_flourish(&mut self, at: f64, step: usize) -> bool {
        let Some(f) = &mut self.flourish else {
            return false;
        };
        if f.on_beat && !step.is_multiple_of(BEAT) {
            return false;
        }
        f.on_beat = false;
        if step.is_multiple_of(2) {
            let (degree, i) = (f.degrees[f.next], f.next);
            f.next += 1;
            if f.next == f.degrees.len() {
                self.flourish = None;
            }
            let secs = self.settings.touch.secs;
            let note = self.touch_note(degree, 0.55 + 0.1 * i as f32, secs);
            self.play_after(at, note);
        }
        true
    }

    /// 句の頭で、低い和音を下から順にはじく
    fn strum(&mut self, at: f64, step: usize) {
        if !self.settings.melody.on
            || !self.strumming
            || self.singing <= 0.0
            || step != 0
            || !self.tune_bar().is_multiple_of(4)
        {
            return;
        }
        let m = &self.settings.melody;
        let (amp, secs) = (m.volume * 0.45, m.secs * 1.3);
        for (i, n) in self.chord().upper.into_iter().enumerate() {
            let mut note = self.melody_note(0, amp, secs);
            note.pitch = self.settings.root + n;
            note.place = Place::Middle;
            self.play_after(at + i as f64 * STRUM_GAP_SECS * self.sample_rate, note);
        }
    }

    fn melody(&mut self, at: f64, step: usize) {
        let m = &self.settings.melody;
        if !m.on || self.hush > at {
            return;
        }
        let (long, amp) = (m.secs * 1.6, m.volume * (0.4 + 0.6 * self.hand.pressure));
        let chord = self.chord();
        if self.singing <= at {
            if step.is_multiple_of(BEAT) && std::mem::take(&mut self.closing) {
                let degree = chord_tone(self.last as f32, None, &self.settings, &chord);
                self.last = degree;
                self.play_after(at, self.melody_note(degree, amp * 0.7, long));
            }
            return;
        }
        let tune_bar = self.tune_bar();
        let (part, place) = melody::place(tune_bar);
        let line = self.songs.line(part, &self.settings);
        let m = &self.settings.melody;
        let through = (place % 4 * BAR + step) as f32 / (4 * BAR) as f32;
        let arc = ARC_DB * (2.0 * (through * std::f32::consts::PI).sin() - 1.0);
        if place == QUESTION || place == ANSWER {
            // 曲の最後だけ、主音を3度打って閉じる
            let level = match step {
                0 => 1.0,
                2 if tune_bar == TUNE - 1 => 0.7,
                4 if tune_bar == TUNE - 1 => 0.6,
                _ => return,
            };
            if let Some(degree) = line.at(place, 0) {
                self.last = degree + self.octave;
                let amp = amp * level * decibels(arc);
                self.play_after(at, self.melody_note(self.last, amp, long));
            }
            return;
        }
        let rhythm = [&m.slow, &m.normal, &m.fast][self.pace];
        if rhythm.as_bytes().get(step) != Some(&b'x') {
            return;
        }
        let Some(degree) = line.at(place, step) else {
            return;
        };
        let weight = match step % BEAT {
            0 => 0,
            4 => 1,
            2 => 2,
            _ => 3,
        };
        let secs = m.secs;
        self.last = degree + self.octave;
        let height = (self.settings.pitch(degree) - self.settings.root - 12.0) / 12.0;
        let human = 0.94 + 0.12 * self.rng.unit();
        let amp = amp * ACCENT[weight] * human * decibels(arc + HIGH_DB * height);
        let note = self.melody_note(self.last, amp, secs);
        if weight == 0 && self.rng.unit() < self.settings.ornaments {
            let cut = self.melody_note(self.last + 1, amp * 0.35, 0.3);
            self.play_after(at, cut);
            self.play_after(at + CUT_SECS * self.sample_rate, note);
        } else {
            self.play_after(at, note);
        }
    }

    fn touch_note(&self, degree: i32, level: f32, secs: f32) -> Note {
        let t = &self.settings.touch;
        self.note(degree, t.volume * level, secs, t.attack, t.instrument)
    }

    fn melody_note(&self, degree: i32, amp: f32, secs: f32) -> Note {
        let m = &self.settings.melody;
        self.note(degree, amp, secs, m.attack, m.instrument)
    }

    fn note(&self, degree: i32, amp: f32, secs: f32, attack: f32, instrument: Instrument) -> Note {
        let painting = self.hand.tool == CueTool::Paint;
        let color = self.tone.color.filter(|_| painting);
        let mut pitch = self.settings.pitch(degree);
        while pitch > TOP_PITCH {
            pitch -= 12.0;
        }
        let mut timbre = self.settings.timbre(color);
        // 高い音ほど倍音が耳に痛い帯域へ入るので、暗くする
        timbre.index *= (1.0 - (pitch - 62.0) / 40.0).clamp(0.4, 1.0);
        Note {
            pitch,
            amp,
            pan: (self.hand.x * 2.0 - 1.0) * 0.8,
            secs,
            attack,
            instrument,
            timbre,
            place: Place::Front,
        }
    }

    /// 描いていない間に静まった度合い。0..1
    fn sinking(&self) -> f32 {
        let bar = self.bar_len();
        let over = self.idle - IDLE_WAIT_BARS * bar;
        ramp(over, f64::from(self.settings.bed.idle_bars) * bar)
    }

    /// 土台が消えた度合い。0..1
    fn gone(&self) -> f32 {
        let wait = f64::from(self.settings.bed.silence_secs) * self.sample_rate;
        ramp(self.idle - wait, SILENCE_FADE_BARS * self.bar_len())
    }

    fn mix(&self) -> Mix {
        let s = &self.settings;
        let chord = self.chord();
        let (idle, gone) = (self.sinking(), self.gone());
        let color = self
            .tone
            .color
            .map_or(0.2, |c| c.v * c.v * (0.3 + 0.7 * c.s));
        let bright = color * (0.7 + 0.3 * self.energy) * (1.0 - idle);
        // 周波数は比で聞こえるので、対数で間を取る
        let bed_cutoff = s.bed.dark_cutoff * (s.bed.bright_cutoff / s.bed.dark_cutoff).powf(bright);
        let soak = if self.soak > 0.0 { SOAK } else { 0.0 };
        Mix {
            volume: s.volume,
            bass: s.root + chord.bass,
            fifth: FIFTH[usize::from(self.weave.base())],
            chord: chord.upper.map(|n| s.root + n),
            bed: if s.bed.on {
                s.bed.volume * (1.0 + (s.bed.idle_level - 1.0) * idle) * (1.0 - gone)
            } else {
                0.0
            },
            bed_cutoff,
            reverb: s.reverb.dry + (s.reverb.wet - s.reverb.dry) * self.tone.water + soak,
            echo: s.echo.volume,
            echo_feedback: s.echo.feedback,
            echo_secs: (self.step_len() * BEAT as f64 / self.sample_rate) as f32,
            muffle: (self.down && self.hand.tool.removes()).then_some(s.remove_cutoff),
        }
    }
}

fn decibels(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn ramp(over: f64, len: f64) -> f32 {
    (over / len.max(1.0)).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use melody::same_note;

    const SR: u32 = 48000;
    const BLOCK: u32 = 480;
    /// 60 BPM の 6/8 の1小節 = 3秒
    const BAR_BLOCKS: u32 = 300;

    fn band(edit: impl FnOnce(&mut MusicSettings)) -> Band {
        let mut s = MusicSettings {
            bpm: 60.0,
            lilt: [1.0; 3],
            ornaments: 0.0,
            ..Default::default()
        };
        s.drift.on = false;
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

    const END: Cue = Cue::StrokeEnd {
        secs: 0.2,
        distance: 0.1,
    };

    fn bake() -> Cue {
        Cue::Dry {
            action: DryAction::Bake,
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
            assert!(out.is_sorted_by_key(|e| e.at));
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

    fn mixes(events: &[(u32, Sound)]) -> Vec<(u32, Mix)> {
        events
            .iter()
            .filter_map(|(at, s)| match s {
                Sound::Mix(m) => Some((*at, *m)),
                Sound::Note(_) => None,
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
    fn crowded_touches_get_softer_and_the_closest_are_dropped() {
        let mut b = band(|s| s.melody.on = false);
        let mut touch = |wait| {
            play(&mut b, wait, None);
            b.cue(&begin(CueTool::Paint, 0.5));
            notes(&play(&mut b, 1, None)).first().map(|n| n.1)
        };
        let first = touch(100).unwrap();
        assert!(touch(3).is_none());
        let second = touch(20).unwrap();
        assert!(second.amp < first.amp && second.pitch != first.pitch);
        assert_eq!(touch(100).unwrap().amp, first.amp);
    }

    #[test]
    fn melody_gets_busier_with_speed_and_rests_in_the_fourth_bar() {
        let run = |speed| {
            let mut b = band(|s| s.touch.on = false);
            b.cue(&begin(CueTool::Paint, 0.5));
            notes(&play(&mut b, BAR_BLOCKS * 4, Some(moving(speed))))
        };
        let (slow, fast) = (run(0.05), run(1.0));
        assert!(slow.len() < fast.len(), "{} {}", slow.len(), fast.len());
        let fourth = BAR_BLOCKS * 3 * BLOCK;
        let last: Vec<_> = fast.iter().filter(|(at, _)| *at >= fourth).collect();
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].0, fourth);
    }

    #[test]
    fn each_beat_is_long_short_middle() {
        let mut b = band(|s| {
            s.touch.on = false;
            s.lilt = [0.37, 0.30, 0.33];
        });
        b.cue(&begin(CueTool::Paint, 0.5));
        // 歌う8分音符の位置が、必ず拍の 0, 0.37, 0.67 のどれかに乗る
        let beat = 72000.0;
        for (at, _) in notes(&play(&mut b, BAR_BLOCKS * 3, Some(moving(1.0)))) {
            let place = (at as f32 / beat).fract();
            assert!(
                [0.0, 0.37, 0.67, 1.0]
                    .iter()
                    .any(|p| (p - place).abs() < 0.001),
                "{place}"
            );
        }
    }

    #[test]
    fn a_short_stroke_is_sung_to_an_end() {
        let mut b = band(|s| s.touch.on = false);
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 5, Some(moving(0.5)));
        b.cue(&END);
        let n = notes(&play(&mut b, BAR_BLOCKS * 4, None));
        assert!(n.len() >= 2, "{n:?}");
        // 歌い続ける 1.7 秒の後の、次の拍の頭まで
        assert!(n.last().unwrap().0 < 4 * SR);
        assert!(n.last().unwrap().1.secs > n[0].1.secs);
    }

    #[test]
    fn a_still_brush_falls_silent() {
        let mut b = band(|s| s.touch.on = false);
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 400, Some(moving(0.0)));
        assert!(notes(&play(&mut b, 1200, Some(moving(0.0)))).is_empty());
    }

    #[test]
    fn every_note_stays_in_the_scale_and_the_tune_ends_on_the_root() {
        let mut b = band(|s| {
            s.touch.on = false;
            s.ornaments = 1.0;
        });
        b.cue(&begin(CueTool::Paint, 0.3));
        let s = MusicSettings::default();
        let all = notes(&play(&mut b, BAR_BLOCKS * 32, Some(moving(1.0))));
        for (_, n) in &all {
            assert!(s.scale.contains(&(n.pitch - s.root).rem_euclid(12.0)));
            assert!(n.pitch <= TOP_PITCH);
        }
        assert!(same_note(all.last().unwrap().1.pitch, s.root));
    }

    #[test]
    fn chords_change_with_the_bars_and_rest_at_home() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        let ev = play(&mut b, BAR_BLOCKS * 5, Some(moving(0.5)));
        let s = MusicSettings::default();
        let chord_at = |bar: u32| {
            let at = bar * BAR_BLOCKS * BLOCK;
            let m = mixes(&ev);
            m.iter().rfind(|(t, _)| *t <= at).unwrap().1.chord
        };
        for bar in 0..5 {
            let c = s.chord(0, bar as usize).upper.map(|n| n + s.root);
            assert_eq!(chord_at(bar), c, "{bar}");
        }
        b.cue(&END);
        let ev = play(&mut b, BAR_BLOCKS * 20, None);
        let home = s.chord(0, 0).upper.map(|n| n + s.root);
        assert!(
            mixes(&ev)
                .iter()
                .filter(|(at, _)| *at >= 3 * BAR_BLOCKS * BLOCK)
                .all(|(_, m)| m.chord == home)
        );
    }

    #[test]
    fn baking_answers_at_once_then_turns_to_the_next_part() {
        let mut b = band(|s| s.melody.on = false);
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 50, None);
        b.cue(&END);
        b.cue(&bake());
        let ev = play(&mut b, 251, None);
        let n = notes(&ev);
        assert_eq!(n.len(), 4, "{n:?}");
        assert_eq!(n[0].0, 0);
        // 拍の頭(1.5 秒)から8分音符で上がる
        assert_eq!(n[1].0, SR);
        assert_eq!(n[2].0, SR + SR / 2);
        assert!(n[1].1.pitch < n[2].1.pitch && n[2].1.pitch < n[3].1.pitch);
        let s = MusicSettings::default();
        let next = s.chord(1, 0).upper.map(|n| n + s.root);
        assert_eq!(mixes(&ev).last().unwrap().1.chord, next);
        // 続けて乾かしても、上行は繰り返さない
        b.cue(&bake());
        assert_eq!(notes(&play(&mut b, 200, None)).len(), 1);
    }

    #[test]
    fn lifting_gives_one_low_note_and_muffles() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Lift, 0.5));
        let ev = play(&mut b, 100, Some(moving(1.0)));
        let n = notes(&ev);
        assert_eq!(n.len(), 1);
        assert!(n[0].1.pitch <= MusicSettings::default().root + 2.0);
        assert!(mixes(&ev)[0].1.muffle.is_some());
        b.cue(&END);
        assert!(mixes(&play(&mut b, 1, None))[0].1.muffle.is_none());
    }

    #[test]
    fn a_touch_is_not_doubled_by_the_melody() {
        let mut b = band(|_| {});
        play(&mut b, BAR_BLOCKS - 5, None);
        b.cue(&begin(CueTool::Paint, 0.5));
        let n = notes(&play(&mut b, 20, Some(moving(1.0))));
        assert_eq!(n.len(), 1);
    }

    #[test]
    fn strumming_joins_only_after_painting_for_a_while() {
        let mut b = band(|s| s.touch.on = false);
        b.cue(&begin(CueTool::Paint, 0.5));
        let ev = notes(&play(&mut b, BAR_BLOCKS * 5, Some(moving(1.0))));
        let head = |bar: u32| {
            let at = bar * BAR_BLOCKS * BLOCK;
            ev.iter()
                .filter(|(t, _)| (at..at + SR / 5).contains(t))
                .count()
        };
        assert!(head(0) <= 1);
        assert_eq!(head(4), 4);
    }

    fn stack(b: &mut Band, count: u8, base: bool) {
        b.cue(&Cue::Stack { count, base });
        for index in 0..count {
            b.cue(&Cue::Layer {
                index,
                color: None,
                strength: 1.0,
            });
        }
    }

    #[test]
    fn layers_that_are_off_stay_silent() {
        let mut b = band(|s| {
            s.touch.on = false;
            s.melody.on = false;
            s.weave.on = false;
        });
        stack(&mut b, 3, false);
        b.cue(&begin(CueTool::Paint, 0.5));
        let mut n = notes(&play(&mut b, BAR_BLOCKS * 5, Some(moving(1.0))));
        b.cue(&bake());
        n.extend(notes(&play(&mut b, BAR_BLOCKS, None)));
        assert_eq!(n, []);
    }

    #[test]
    fn dried_layers_sing_by_themselves_and_more_layers_sing_more() {
        let heard = |count| {
            let mut b = band(|_| {});
            stack(&mut b, count, false);
            notes(&play(&mut b, BAR_BLOCKS * 16, None)).len()
        };
        assert_eq!(heard(0), 0);
        assert!(heard(1) >= 4 && heard(1) < heard(3) && heard(3) < heard(8));
    }

    #[test]
    fn a_new_layer_introduces_itself_at_the_next_bar() {
        let mut b = band(|_| {});
        stack(&mut b, 0, false);
        play(&mut b, 50, None);
        stack(&mut b, 1, false);
        let n = notes(&play(&mut b, BAR_BLOCKS, None));
        assert_eq!(n[0].0, (BAR_BLOCKS - 50) * BLOCK);
    }

    #[test]
    fn a_base_thickens_the_bass() {
        let mut b = band(|_| {});
        let plain = mixes(&play(&mut b, 1, None))[0].1.fifth;
        stack(&mut b, 0, true);
        assert!(mixes(&play(&mut b, 1, None))[0].1.fifth > plain);
    }

    #[test]
    fn left_alone_the_bed_sinks_then_goes_and_drifting_notes_go_on() {
        let mut b = band(|s| s.drift.on = true);
        let ev = play(&mut b, BAR_BLOCKS * 40, None);
        let beds: Vec<f32> = mixes(&ev).iter().map(|(_, m)| m.bed).collect();
        assert!(beds.is_sorted_by(|a, b| a >= b));
        assert!(beds.contains(&(beds[0] * 0.5)));
        assert_eq!(*beds.last().unwrap(), 0.0);
        let late = BAR_BLOCKS * 35 * BLOCK;
        assert!(notes(&ev).iter().any(|(at, _)| *at > late));
    }

    #[test]
    fn lost_end_cue_stops_the_melody() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, 500, None);
        assert!(notes(&play(&mut b, 1000, None)).is_empty());
    }
}
