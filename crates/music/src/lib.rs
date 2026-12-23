//! 演奏: 合図の列を、和音と拍に乗った音の列に変える。音の合成は synth が受け持つ。
//!
//! 時刻はサンプル数で数え、[`Band::advance`] で進める。

mod phrase;
mod settings;
mod weave;

pub use settings::{
    ArpLayer, BassLayer, BeatLayer, BedLayer, Chord, DriftLayer, DriftLoop, Echo, HueInstrument,
    HueTimbre, Instrument, KeysLayer, MelodyLayer, MusicSettings, Part, Reverb, Scenes, Timbre,
    TouchLayer, WeaveLayer,
};

use cue::{BrushTone, Cue, CueTool, DryAction};
use phrase::{hit_at, note_at};
use weave::{Layer, PHRASE_BARS, Weave};

/// 1小節と1拍の16分音符の数
pub(crate) const BAR: usize = 16;
const BEAT: usize = 4;
/// 1つの節の小節数と、AABB の1曲の小節数
pub(crate) const PART: usize = 8;
const TUNE: usize = PART * 4;

/// 動きの合図がこの秒数途切れたら、終了の合図を取りこぼしたとみなして筆を上げる
const LOST_SECS: f64 = 0.5;
/// これより遅い筆は止まっているとみなす
const STILL_SPEED: f32 = 0.02;
/// 曲が消えるのにかける小節数
const SILENCE_FADE_BARS: f64 = 8.0;

/// 描く勢いが追いつく秒数と、描くのをやめて冷める秒数
const ENERGY_RISE_SECS: f64 = 4.0;
const ENERGY_FALL_SECS: f64 = 8.0;
/// 場面を下がるときの敷居の割合。境目の近くで行き来させない
const SCENE_OUT: f32 = 0.7;

/// 分散和音の強さ(拍2つぶん)と、筆が速いときの裏の強さ
const ACCENT: [f32; 8] = [1.0, 0.55, 0.7, 0.8, 0.6, 0.5, 0.95, 0.5];
const EVEN_ACCENT: f32 = 0.85;
/// 電子ピアノの和音を下から順にずらす秒数
const ROLL_SECS: f64 = 0.016;

/// 譜面の 9 で打ったときの大きさ
const KICK: f32 = 0.42;
const SNARE: f32 = 0.24;
const HAT: f32 = 0.16;
/// 裏の16分のハイハットを鳴らす確率
const HAT_GHOST: f32 = 0.6;
const SNARE_LATE_SECS: f64 = 0.01;

/// 続けて下ろした筆の音は、この間隔までは小さく短くし、もっと詰まれば鳴らさない
const CROWDED_SECS: f64 = 0.4;
const TOO_CLOSE_SECS: f64 = 0.08;
/// 乾かしたときの上行を続けて鳴らさない小節数
const FLOURISH_REST_BARS: u64 = 4;
/// 全体を濡らした後、残響が深いままの小節数と深さ
const SOAK_BARS: f64 = 2.0;
const SOAK: f32 = 0.25;

/// 描いていない間、層の声はこの割合まで小さくなる
const WEAVE_QUIET: f32 = 0.7;
/// 声が増えたときに1声を控える度合い。0.5 で全体の大きさが変わらず、小さいほど層の数だけ厚くなる
const CROWD_EASE: f32 = 0.25;

/// 耳に痛くなる高さを避け、これより上はオクターブ下げる
const TOP_PITCH: f32 = 91.0;

/// 描く勢いで選ぶ場面。後ろほど音が多い
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Scene {
    Quiet,
    Arp,
    Beat,
    Full,
}

impl Scene {
    fn pick<T: Copy>(self, by_scene: [T; 4]) -> T {
        by_scene[self as usize]
    }

    /// 上がるのは1小節に1段。下がるのは一度に
    fn next(self, energy: f32, edges: &Scenes) -> Self {
        let mut to = Self::Quiet;
        for (scene, edge) in [
            (Self::Arp, edges.arp),
            (Self::Beat, edges.beat),
            (Self::Full, edges.full),
        ] {
            let edge = if self >= scene {
                edge * SCENE_OUT
            } else {
                edge
            };
            if energy <= edge {
                break;
            }
            to = scene;
            if scene > self {
                break;
            }
        }
        to
    }
}

/// 音の奥行き。奥ほど残響が深い
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Front,
    Middle,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// MIDI ノート番号。打楽器では使わない
    pub pitch: f32,
    pub amp: f32,
    /// -1(左)..1(右)
    pub pan: f32,
    pub secs: f32,
    pub instrument: Instrument,
    pub timbre: Timbre,
    pub place: Place,
}

/// 鳴り続ける音の目標値。synth がなめらかに追う
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub volume: f32,
    /// 鳴り続ける和音(MIDI ノート番号)
    pub chord: [f32; 4],
    pub bed: f32,
    pub bed_cutoff: f32,
    /// バスドラムのたびに、ほかの音を沈ませる割合
    pub pump: f32,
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

/// 8分音符で並べる、和音の梯子の3段
struct Flourish {
    rungs: [i32; 3],
    next: usize,
    /// 拍の頭まで待つ
    on_beat: bool,
}

/// 乱数の種は固定で、同じ合図からは同じ音楽になる
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// 0..1
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
}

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
    scene: Scene,
    hand: Hand,
    down: bool,
    /// 最後の動きの合図からのサンプル数
    silent: f64,
    /// 最後に筆を下ろした音からのサンプル数
    since_touch: f64,
    /// 筆を下ろして最後に鳴らした高さ
    last_touch: f32,
    /// 描いていないサンプル数
    idle: f64,
    /// 残響が深いサンプル数の残り
    soak: f64,
    /// 描く勢い。0..1
    energy: f32,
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
            scene: Scene::Quiet,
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
            last_touch: 0.0,
            idle: 0.0,
            soak: 0.0,
            energy: 0.0,
            flourish: None,
            last_flourish: None,
            weave: Weave::default(),
            tone: BrushTone::default(),
            waiting: None,
            later: Vec::with_capacity(128),
            mix_dirty: true,
            last_mix: None,
        }
    }

    /// 拍と曲の位置は保つ
    pub fn set_settings(&mut self, settings: MusicSettings) {
        self.settings = settings.sanitized();
        self.until_step = self.until_step.min(self.step_len() * 2.0);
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
                }
            }
            Cue::StrokeEnd { .. } => self.lift(),
            Cue::Brush(tone) => {
                self.tone = tone;
                self.mix_dirty = true;
            }
            Cue::Dry { action } => self.dry(action),
            Cue::Stack { count, base } => self.weave.set_stack(usize::from(count), base),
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
        if !touch.on || gap < TOO_CLOSE_SECS {
            return;
        }
        self.since_touch = 0.0;
        let chord = self.chord();
        let crowded = gap < CROWDED_SECS;
        let note = if tool.removes() {
            self.touch_note(chord.bass + 12.0, 0.8, touch.secs)
        } else {
            let height = touch.low + (1.0 - y) * touch.range;
            // 続けざまなら、直前と同じ音を避ける
            let avoid = crowded.then_some(self.last_touch);
            self.last_touch = chord.rung(chord.nearest(height, avoid));
            if crowded {
                self.touch_note(self.last_touch, 0.6, touch.secs * 0.5)
            } else {
                self.touch_note(self.last_touch, 1.0, touch.secs)
            }
        };
        if touch.quantize && self.scene >= Scene::Beat {
            self.waiting = Some(note);
        } else {
            self.play(note);
        }
    }

    fn lift(&mut self) {
        self.down = false;
        self.mix_dirty = true;
    }

    /// 曲が消えていたら、今の小節から始め直す
    fn wake(&mut self) {
        if self.gone() >= 1.0 {
            self.origin = self.bar as i64;
            self.next_part = false;
        }
        self.idle = 0.0;
        self.mix_dirty = true;
    }

    /// すぐに1音で応え、拍に合わせて句を続ける
    fn dry(&mut self, action: DryAction) {
        self.wake();
        self.next_part |= action == DryAction::Bake;
        if action == DryAction::Rewet {
            self.soak = SOAK_BARS * self.bar_len();
        }
        if !self.settings.touch.on {
            return;
        }
        let secs = self.settings.touch.secs;
        let (rung, rungs) = match action {
            DryAction::Bake => (3, Some([4, 5, 7])),
            DryAction::Stop => (6, Some([5, 4, 3])),
            DryAction::Rewet => (5, None),
        };
        self.play(self.touch_note(self.chord().rung(rung), 0.8, secs));
        let rested = self
            .last_flourish
            .is_none_or(|at| self.bar >= at + FLOURISH_REST_BARS);
        if let Some(rungs) = rungs
            && (rested || action != DryAction::Bake)
        {
            self.last_flourish = Some(self.bar);
            self.flourish = Some(Flourish {
                rungs,
                next: 0,
                on_beat: true,
            });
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
            let swing = f64::from(self.settings.swing);
            let share = if self.step.is_multiple_of(2) {
                1.0 + swing
            } else {
                1.0 - swing
            };
            self.step += 1;
            self.until_step += self.step_len() * share;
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
        self.soak -= frames;
    }

    fn warm(&mut self, frames: f64) {
        let h = self.hand;
        let target = if self.down && h.speed > STILL_SPEED {
            let quick = h.speed / self.settings.arp.fast_speed;
            0.2 + 0.6 * quick.min(1.0) + 0.2 * h.pressure
        } else {
            0.0
        };
        let secs = if target > self.energy {
            ENERGY_RISE_SECS
        } else {
            ENERGY_FALL_SECS
        };
        let rate = 1.0 - (-frames / (secs * self.sample_rate)).exp();
        self.energy += (target - self.energy) * rate as f32;
    }

    fn step_len(&self) -> f64 {
        self.sample_rate * 60.0 / f64::from(self.settings.bpm) / BEAT as f64
    }

    fn bar_len(&self) -> f64 {
        self.step_len() * BAR as f64
    }

    /// 曲の中の何小節目か
    fn tune_bar(&self) -> usize {
        (self.bar as i64 - self.origin).rem_euclid(TUNE as i64) as usize
    }

    /// (A なら 0、B なら 1, 節の中の小節)
    fn part(&self) -> (usize, usize) {
        let bar = self.tune_bar();
        (bar / (PART * 2), bar % PART)
    }

    fn chord(&self) -> Chord {
        let (part, bar) = self.part();
        self.settings.chord(part, bar)
    }

    fn play(&mut self, note: Note) {
        self.play_after(0.0, note);
    }

    /// 音声のスレッドでメモリを確保しないよう、あふれた分は捨てる
    fn play_after(&mut self, wait: f64, note: Note) {
        if self.later.len() < self.later.capacity() && note.amp > 0.0 {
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
        if let Some(note) = self.waiting.take() {
            self.play_after(at, note);
        }
        self.drift(at);
        self.weave(at, step);
        self.keys(at, step);
        self.play_flourish(at, step);
        self.melody(at, step);
        if self.scene >= Scene::Arp {
            self.arp(at, step);
        }
        if self.scene >= Scene::Beat {
            self.bass(at, step);
            self.beat(at, step);
        }
    }

    fn start_bar(&mut self) {
        self.bar = self.step / BAR as u64;
        if std::mem::take(&mut self.next_part) {
            // 直前の小節がいた節の、次の節の頭をここに合わせる
            let before = (self.bar as i64 - 1 - self.origin).rem_euclid(TUNE as i64) as usize;
            let head = if before < PART * 2 { PART * 2 } else { 0 };
            self.origin = self.bar as i64 - head as i64;
        }
        self.scene = self.scene.next(self.energy, &self.settings.scenes);
    }

    fn drift(&mut self, at: f64) {
        if !self.settings.drift.on || !self.step.is_multiple_of(BEAT as u64) {
            return;
        }
        let chord = self.chord();
        let beat = self.step / BEAT as u64;
        for i in 0..self.settings.drift.loops.len() {
            let drift = &self.settings.drift;
            let l = drift.loops[i];
            // 周期の途中から始め、最初の拍に重ならないようにする
            if beat % u64::from(l.beats) == u64::from(l.beats / 2) {
                let note = Note {
                    pitch: chord.rung(chord.nearest(l.note, None)),
                    amp: drift.volume,
                    pan: l.pan,
                    secs: drift.secs,
                    instrument: drift.instrument,
                    timbre: self.settings.plain_timbre,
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
            let pitch = self.weave.introduce(i, &chord);
            let mut note = self.layer_note(i, pitch);
            note.amp *= 1.3;
            self.play_after(at, note);
            return;
        }
        let bar = (self.bar as i64 - self.origin) as u64;
        let phrase = bar / PHRASE_BARS as u64;
        let eighth = (bar as usize % PHRASE_BARS * BAR + step) / 2;
        // 曲が消えた後は1声だけ残す
        let together = if self.gone() > 0.0 {
            1
        } else {
            self.settings.weave.together
        };
        for i in 0..weave::MAX_VOICES {
            if self.weave.sings(i, phrase, together)
                && let Some(pitch) = self.weave.sing(i, eighth, &chord)
            {
                self.play_after(at, self.layer_note(i, pitch));
            }
        }
    }

    fn layer_note(&self, index: usize, pitch: f32) -> Note {
        let w = &self.settings.weave;
        let layer = self.weave.layer(index);
        let (instrument, level) = w.instrument(layer.color);
        let crowd = self.weave.singing(w.together).max(1) as f32;
        let quiet = self.scene.pick([WEAVE_QUIET, 0.85, 1.0, 1.0]);
        // 下から左右へ交互に広げる
        let side = if index.is_multiple_of(2) { -1.0 } else { 1.0 };
        Note {
            pitch: under_top(pitch),
            amp: w.volume * level * layer.strength.min(1.5) * quiet / crowd.powf(CROWD_EASE),
            pan: side * (0.2 + 0.07 * index as f32),
            secs: w.secs * (1.0 - 0.07 * index as f32),
            instrument,
            timbre: self.settings.timbre(layer.color),
            place: Place::Middle,
        }
    }

    /// 和音をそっと置く。下地があれば、いちばん下に低い音を足す
    fn keys(&mut self, at: f64, step: usize) {
        let k = &self.settings.keys;
        let hit = hit_at(&k.hits, self.tune_bar(), step);
        if !k.on || hit <= 0.0 {
            return;
        }
        let amp = k.volume * hit * self.scene.pick([0.8, 0.9, 1.0, 1.0]) * (1.0 - self.gone());
        let secs = k.secs;
        let chord = self.chord();
        let low = self.weave.base().then_some(chord.bass);
        for (i, pitch) in low.into_iter().chain(chord.upper).enumerate() {
            let note = Note {
                pitch,
                amp,
                pan: 0.2 * i as f32 - 0.3,
                secs,
                instrument: Instrument::Keys,
                timbre: self.settings.plain_timbre,
                place: Place::Middle,
            };
            self.play_after(at + i as f64 * ROLL_SECS * self.sample_rate, note);
        }
    }

    fn play_flourish(&mut self, at: f64, step: usize) {
        let Some(f) = &mut self.flourish else {
            return;
        };
        if !step.is_multiple_of(if f.on_beat { BEAT } else { 2 }) {
            return;
        }
        f.on_beat = false;
        let (rung, i) = (f.rungs[f.next], f.next);
        f.next += 1;
        if f.next == f.rungs.len() {
            self.flourish = None;
        }
        let level = 0.6 + 0.1 * i as f32;
        let note = self.touch_note(self.chord().rung(rung), level, self.settings.touch.secs);
        self.play_after(at, note);
    }

    fn melody(&mut self, at: f64, step: usize) {
        let m = self.settings.melody;
        let (part, bar) = self.part();
        let full = self.scene == Scene::Full;
        if !m.on || !step.is_multiple_of(2) || (!full && bar % 4 >= 2) {
            return;
        }
        let tune = &self.settings.part(part).tune;
        let Some((pitch, eighths)) = note_at(tune, bar, step / 2) else {
            return;
        };
        let level = if full {
            0.85 + 0.3 * self.hand.pressure
        } else {
            m.far * (1.0 - self.gone())
        };
        let mut note = Note {
            pitch: under_top(pitch),
            amp: m.volume * level,
            pan: -0.12,
            secs: self.secs(eighths * 2),
            instrument: m.instrument,
            timbre: self.brush_timbre(),
            place: if full { Place::Front } else { Place::Middle },
        };
        self.play_after(at, note);
        if full {
            note.pitch += 12.0;
            note.amp *= 0.22;
            note.pan = 0.35;
            self.play_after(at, note);
        }
    }

    /// 筆の高さで音域が、速さで裏の細かさが変わる
    fn arp(&mut self, at: f64, step: usize) {
        let a = &self.settings.arp;
        let bar = self.tune_bar();
        if !a.on {
            return;
        }
        let Some((index, _)) = note_at(&a.notes, bar, step) else {
            return;
        };
        let quick = (self.hand.speed / a.fast_speed).min(1.0);
        let mut accent = ACCENT[step % ACCENT.len()];
        if step % 2 == 1 {
            accent += (EVEN_ACCENT - accent) * quick;
        }
        let octave = match self.hand.y {
            y if y < 0.33 => 24.0,
            y if y > 0.67 => 0.0,
            _ => 12.0,
        };
        let lift = if bar % 4 == 3 && step > 9 { 12.0 } else { 0.0 };
        let upper = self.chord().upper;
        let pitch = upper[(index.max(0.0) as usize).min(upper.len() - 1)] + octave + lift;
        let level = self.scene.pick([0.0, 0.65, 0.8, 1.0]) * accent;
        let note = Note {
            pitch: under_top(pitch),
            amp: a.volume * level * (0.85 + 0.3 * self.rng.unit()),
            pan: (step as f32 * 2.4).sin() * 0.55,
            secs: a.secs,
            instrument: Instrument::Keys,
            timbre: self.brush_timbre(),
            place: Place::Front,
        };
        let late = f64::from(self.rng.unit()) * 0.008 * self.sample_rate;
        self.play_after(at + late, note);
    }

    fn bass(&mut self, at: f64, step: usize) {
        let b = &self.settings.bass;
        if !b.on {
            return;
        }
        if let Some((up, steps)) = note_at(&b.notes, self.tune_bar(), step) {
            let note = Note {
                pitch: self.chord().bass + up,
                amp: b.volume,
                pan: 0.0,
                secs: self.secs(steps),
                instrument: Instrument::Bass,
                timbre: self.settings.plain_timbre,
                place: Place::Front,
            };
            self.play_after(at, note);
        }
    }

    fn beat(&mut self, at: f64, step: usize) {
        let b = &self.settings.beat;
        if !b.on {
            return;
        }
        let bar = self.tune_bar();
        let level = b.volume * self.scene.pick([0.0, 0.0, 0.75, 1.0]);
        let [kick, snare, hat] = [&b.kick, &b.snare, &b.hat].map(|l| level * hit_at(l, bar, step));
        let drum = |instrument, amp, pan, secs| Note {
            pitch: 60.0,
            amp,
            pan,
            secs,
            instrument,
            timbre: self.settings.plain_timbre,
            place: Place::Front,
        };
        let open = bar % 2 == 1 && step == 14;
        let kick = drum(Instrument::Kick, KICK * kick, 0.0, 1.0);
        let snare = drum(Instrument::Snare, SNARE * snare, 0.06, 0.7);
        let mut hat = drum(
            Instrument::Hat,
            HAT * hat,
            0.3,
            if open { 0.11 } else { 0.028 },
        );
        hat.amp *= 0.8 + 0.4 * self.rng.unit();
        if step % 2 == 1 && self.rng.unit() > HAT_GHOST {
            hat.amp = 0.0;
        }
        self.play_after(at, kick);
        self.play_after(at + SNARE_LATE_SECS * self.sample_rate, snare);
        self.play_after(at, hat);
    }

    fn secs(&self, steps: usize) -> f32 {
        (steps as f64 * self.step_len() / self.sample_rate) as f32
    }

    fn brush_timbre(&self) -> Timbre {
        let painting = self.hand.tool == CueTool::Paint;
        self.settings.timbre(self.tone.color.filter(|_| painting))
    }

    fn touch_note(&self, pitch: f32, level: f32, secs: f32) -> Note {
        let t = &self.settings.touch;
        let pitch = under_top(pitch);
        let mut timbre = self.brush_timbre();
        // 高い音ほど倍音が耳に痛い帯域へ入るので、暗くする
        timbre.index *= (1.0 - (pitch - 62.0) / 40.0).clamp(0.4, 1.0);
        Note {
            pitch,
            amp: t.volume * level,
            pan: (self.hand.x * 2.0 - 1.0) * 0.8,
            secs,
            instrument: t.instrument,
            timbre,
            place: Place::Front,
        }
    }

    /// 曲が消えた度合い。0..1
    fn gone(&self) -> f32 {
        let wait = f64::from(self.settings.bed.silence_secs) * self.sample_rate;
        ((self.idle - wait) / (SILENCE_FADE_BARS * self.bar_len())).clamp(0.0, 1.0) as f32
    }

    fn mix(&self) -> Mix {
        let s = &self.settings;
        let color = self
            .tone
            .color
            .map_or(0.5, |c| c.v * c.v * (0.3 + 0.7 * c.s));
        let heat = self.scene.pick([0.05, 0.25, 0.45, 1.0]);
        let bright = (heat * (0.7 + 0.5 * color)).min(1.0);
        let level = s.bed.quiet + (1.0 - s.bed.quiet) * self.scene.pick([0.0, 0.2, 0.4, 1.0]);
        let soak = if self.soak > 0.0 { SOAK } else { 0.0 };
        Mix {
            volume: s.volume,
            chord: self.chord().upper,
            bed: if s.bed.on {
                s.bed.volume * level * (1.0 - self.gone())
            } else {
                0.0
            },
            // 周波数は比で聞こえるので、対数で間を取る
            bed_cutoff: s.bed.dark_cutoff * (s.bed.bright_cutoff / s.bed.dark_cutoff).powf(bright),
            pump: s.beat.pump,
            reverb: s.reverb.dry + (s.reverb.wet - s.reverb.dry) * self.tone.water + soak,
            echo: s.echo.volume,
            echo_feedback: s.echo.feedback,
            echo_secs: self.secs(3),
            muffle: (self.down && self.hand.tool.removes()).then_some(s.remove_cutoff),
        }
    }
}

fn under_top(mut pitch: f32) -> f32 {
    while pitch > TOP_PITCH {
        pitch -= 12.0;
    }
    pitch
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48000;
    const BLOCK: u32 = 480;
    /// 60 BPM の 4/4 の1小節 = 4秒
    const BAR_BLOCKS: u32 = 400;

    fn band(edit: impl FnOnce(&mut MusicSettings)) -> Band {
        let mut s = MusicSettings {
            bpm: 60.0,
            swing: 0.0,
            ..Default::default()
        };
        s.drift.on = false;
        edit(&mut s);
        Band::new(s, SR)
    }

    /// 筆を下ろした音だけ
    fn touch_only(s: &mut MusicSettings) {
        s.melody.on = false;
        s.keys.on = false;
        s.arp.on = false;
        s.bass.on = false;
        s.beat.on = false;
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

    const BAKE: Cue = Cue::Dry {
        action: DryAction::Bake,
    };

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

    fn count(events: &[(u32, Sound)], instrument: Instrument) -> usize {
        notes(events)
            .iter()
            .filter(|(_, n)| n.instrument == instrument)
            .count()
    }

    #[test]
    fn touch_sounds_at_once_and_higher_up_the_canvas_is_higher() {
        let first = |y| {
            let mut b = band(touch_only);
            play(&mut b, 5, None);
            b.cue(&begin(CueTool::Paint, y));
            let n = notes(&play(&mut b, 1, None));
            assert_eq!(n[0].0, 0);
            n[0].1.pitch
        };
        assert!(first(0.0) > first(0.5) && first(0.5) > first(1.0));
    }

    #[test]
    fn touch_waits_for_the_next_sixteenth_only_while_the_beat_plays() {
        let mut b = band(|s| {
            touch_only(s);
            s.scenes = Scenes {
                arp: 0.0,
                beat: 0.0,
                full: 2.0,
            };
        });
        b.cue(&begin(CueTool::Paint, 0.5));
        assert_eq!(notes(&play(&mut b, 1, None))[0].0, 0);
        play(&mut b, BAR_BLOCKS * 2 + 4, Some(moving(0.5)));
        b.cue(&begin(CueTool::Paint, 0.5));
        assert_eq!(notes(&play(&mut b, 30, None))[0].0, 12000 - 5 * BLOCK);
    }

    #[test]
    fn crowded_touches_get_softer_and_the_closest_are_dropped() {
        let mut b = band(touch_only);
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
    fn painting_on_brings_in_the_arp_then_the_beat_then_everything() {
        let mut b = band(|_| {});
        play(&mut b, BAR_BLOCKS, None);
        assert_eq!(b.scene, Scene::Quiet);
        b.cue(&begin(CueTool::Paint, 0.5));
        let mut seen = Vec::new();
        for _ in 0..6 {
            let ev = play(&mut b, BAR_BLOCKS, Some(moving(1.0)));
            seen.push((b.scene, count(&ev, Instrument::Kick)));
        }
        let scenes: Vec<Scene> = seen.iter().map(|s| s.0).collect();
        assert!(scenes.is_sorted());
        for scene in [Scene::Arp, Scene::Beat, Scene::Full] {
            assert!(scenes.contains(&scene), "{scenes:?}");
        }
        for (scene, kicks) in seen {
            assert_eq!(kicks > 0, scene >= Scene::Beat);
        }
        b.cue(&END);
        play(&mut b, BAR_BLOCKS * 8, None);
        assert_eq!(b.scene, Scene::Quiet);
    }

    #[test]
    fn a_slow_brush_never_reaches_the_full_scene() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, BAR_BLOCKS * 12, Some(moving(0.04)));
        assert_eq!(b.scene, Scene::Beat);
    }

    #[test]
    fn scenes_do_not_flicker_around_an_edge() {
        let s = Scenes::default();
        assert_eq!(Scene::Arp.next(s.beat * 0.9, &s), Scene::Arp);
        assert_eq!(Scene::Beat.next(s.beat * 0.9, &s), Scene::Beat);
        assert_eq!(Scene::Quiet.next(1.0, &s), Scene::Arp);
        assert_eq!(Scene::Full.next(0.0, &s), Scene::Quiet);
    }

    #[test]
    fn every_pitched_note_is_in_the_scale_and_not_too_high() {
        let mut b = band(|s| s.drift.on = true);
        stack(&mut b, 8, true);
        b.cue(&begin(CueTool::Paint, 0.0));
        let all = notes(&play(&mut b, BAR_BLOCKS * 33, Some(moving(1.0))));
        for (_, n) in &all {
            let drum = [Instrument::Kick, Instrument::Snare, Instrument::Hat];
            if !drum.contains(&n.instrument) {
                assert!([0.0, 2.0, 4.0, 5.0, 7.0, 9.0, 11.0].contains(&n.pitch.rem_euclid(12.0)));
                assert!(n.pitch <= TOP_PITCH + 12.0);
            }
        }
        assert!(all.iter().all(|(_, n)| n.amp > 0.0 && n.secs > 0.0));
    }

    #[test]
    fn swing_delays_the_offbeats() {
        let mut b = band(|s| {
            touch_only(s);
            s.beat.on = true;
            s.swing = 0.2;
            s.scenes = Scenes {
                arp: 0.0,
                beat: 0.0,
                full: 0.0,
            };
        });
        b.cue(&begin(CueTool::Paint, 0.5));
        let ev = play(&mut b, BAR_BLOCKS * 6, Some(moving(1.0)));
        for (at, n) in notes(&ev) {
            if n.instrument == Instrument::Hat {
                assert!([0, 14400].contains(&(at % 24000)), "{at}");
            }
        }
    }

    #[test]
    fn baking_answers_at_once_then_turns_to_the_next_part() {
        let mut b = band(touch_only);
        play(&mut b, 50, None);
        b.cue(&BAKE);
        let ev = play(&mut b, BAR_BLOCKS - 49, None);
        let n = notes(&ev);
        assert_eq!(n.len(), 4, "{n:?}");
        assert_eq!(n[0].0, 0);
        // 拍の頭(1 秒)から8分音符で上がる
        assert_eq!(n[1].0, SR / 2);
        assert_eq!(n[2].0, SR);
        assert!(n.is_sorted_by(|a, b| a.1.pitch < b.1.pitch));
        let next = MusicSettings::default().chord(1, 0).upper;
        assert_eq!(mixes(&ev).last().unwrap().1.chord, next);
        // 続けて乾かしても、上行は繰り返さない
        b.cue(&BAKE);
        assert_eq!(notes(&play(&mut b, 200, None)).len(), 1);
    }

    #[test]
    fn lifting_gives_one_low_note_and_muffles() {
        let mut b = band(touch_only);
        b.cue(&begin(CueTool::Lift, 0.5));
        let ev = play(&mut b, 100, Some(moving(1.0)));
        let n = notes(&ev);
        assert_eq!(n.len(), 1);
        assert!(n[0].1.pitch < MusicSettings::default().touch.low);
        assert!(mixes(&ev)[0].1.muffle.is_some());
        b.cue(&END);
        assert!(mixes(&play(&mut b, 1, None))[0].1.muffle.is_none());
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
            touch_only(s);
            s.touch.on = false;
            s.weave.on = false;
        });
        stack(&mut b, 3, false);
        b.cue(&begin(CueTool::Paint, 0.5));
        let mut n = notes(&play(&mut b, BAR_BLOCKS * 5, Some(moving(1.0))));
        b.cue(&BAKE);
        n.extend(notes(&play(&mut b, BAR_BLOCKS, None)));
        assert_eq!(n, []);
    }

    #[test]
    fn dried_layers_sing_by_themselves_and_more_layers_sing_more() {
        let heard = |count| {
            let mut b = band(touch_only);
            stack(&mut b, count, false);
            notes(&play(&mut b, BAR_BLOCKS * 16, None)).len()
        };
        assert_eq!(heard(0), 0);
        assert!(heard(1) >= 4 && heard(1) < heard(3) && heard(3) < heard(8));
    }

    #[test]
    fn a_new_layer_introduces_itself_at_the_next_bar() {
        let mut b = band(touch_only);
        stack(&mut b, 0, false);
        play(&mut b, 50, None);
        stack(&mut b, 1, false);
        let n = notes(&play(&mut b, BAR_BLOCKS, None));
        assert_eq!(n[0].0, (BAR_BLOCKS - 50) * BLOCK);
    }

    #[test]
    fn a_base_adds_a_low_note_to_the_chord() {
        let lowest = |base| {
            let mut b = band(|_| {});
            stack(&mut b, 0, base);
            let n = notes(&play(&mut b, 20, None));
            n.iter().map(|n| n.1.pitch).fold(f32::MAX, f32::min)
        };
        assert_eq!(lowest(true), MusicSettings::default().chord(0, 0).bass);
        assert!(lowest(false) > lowest(true));
    }

    #[test]
    fn left_alone_the_music_goes_and_only_drifting_notes_stay() {
        let mut b = band(|s| s.drift.on = true);
        let ev = play(&mut b, BAR_BLOCKS * 40, None);
        assert_eq!(mixes(&ev).last().unwrap().1.bed, 0.0);
        let late = BAR_BLOCKS * 30 * BLOCK;
        let n = notes(&ev);
        let mut late = n.iter().filter(|(at, _)| *at > late).peekable();
        assert!(late.peek().is_some());
        assert!(late.all(|(_, n)| n.place == Place::Back));
        play(&mut b, BAR_BLOCKS / 2, None);
        b.cue(&begin(CueTool::Paint, 0.5));
        assert!(mixes(&play(&mut b, 1, None))[0].1.bed > 0.0);
        assert_eq!(b.tune_bar(), 0);
    }

    #[test]
    fn a_lost_end_cue_lets_the_music_calm_down() {
        let mut b = band(|_| {});
        b.cue(&begin(CueTool::Paint, 0.5));
        play(&mut b, BAR_BLOCKS * 4, Some(moving(1.0)));
        assert!(b.scene > Scene::Quiet);
        play(&mut b, BAR_BLOCKS * 12, None);
        assert_eq!(b.scene, Scene::Quiet);
    }
}
