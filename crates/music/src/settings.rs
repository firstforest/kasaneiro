//! 演奏の設定(`assets/music/*.json`)。省いた欄は既定値、知らない欄はエラーになる。
//! 音の高さは MIDI ノート番号(60 = 真ん中のド)、譜面の書き方は `phrase`。

use crate::phrase::{check_hits, check_notes};
use crate::{BAR, PART};
use cue::Hsv;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MusicSettings {
    /// 全体の音量。0..1
    pub volume: f32,
    /// 1分あたりの4分音符の数。拍子は 4/4
    pub bpm: f32,
    /// 裏の16分音符を遅らせる割合。0 で均等
    pub swing: f32,
    pub chords: BTreeMap<String, Chord>,
    /// A を2回、B を2回で1曲
    pub part_a: Part,
    pub part_b: Part,
    pub scenes: Scenes,
    pub touch: TouchLayer,
    pub melody: MelodyLayer,
    pub keys: KeysLayer,
    pub arp: ArpLayer,
    pub bass: BassLayer,
    pub beat: BeatLayer,
    pub bed: BedLayer,
    pub weave: WeaveLayer,
    pub drift: DriftLayer,
    pub echo: Echo,
    pub reverb: Reverb,
    /// 削る・消すあいだ、全体をこの周波数(Hz)より上でこもらせる
    pub remove_cutoff: f32,
    /// 筆の色 → 音色。色相がいちばん近いものを使う
    pub timbres: Vec<HueTimbre>,
    /// 線画と、色を含まない筆の音色
    pub plain_timbre: Timbre,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Instrument {
    /// 電子ピアノ
    Keys,
    /// 伸びる硝子
    Glass,
    /// 打って消える鐘
    Bell,
    /// ゆっくり膨らむ柔らかい音
    Soft,
    Bass,
    Kick,
    Snare,
    Hat,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chord {
    pub bass: f32,
    pub upper: [f32; 4],
}

impl Chord {
    /// `upper` の音をオクターブごとに低い順へ並べた梯子の `step` 段目。0 は 48(C3)以上のいちばん低い音
    pub fn rung(&self, step: i32) -> f32 {
        const LOWEST: f32 = 48.0;
        let mut ladder = self.upper.map(|n| (n - LOWEST).rem_euclid(12.0));
        ladder.sort_unstable_by(f32::total_cmp);
        let len = ladder.len() as i32;
        LOWEST + ladder[step.rem_euclid(len) as usize] + 12.0 * step.div_euclid(len) as f32
    }

    /// `pitch` にいちばん近い段。`avoid` の高さは選ばない
    pub fn nearest(&self, pitch: f32, avoid: Option<f32>) -> i32 {
        (-12..28)
            .filter(|i| avoid != Some(self.rung(*i)))
            .min_by(|a, b| {
                let far = |i: i32| (self.rung(i) - pitch).abs();
                far(*a).total_cmp(&far(*b))
            })
            .unwrap_or(0)
    }
}

/// 8小節の節
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// 1小節ごとの和音の名前を空白で区切った列
    pub chords: String,
    /// 旋律。1行が1小節で、8分音符8つ
    pub tune: Vec<String>,
}

/// 描く勢い(0..1)がここを超えると、次の小節から音が加わる。下がるときは 0.7 倍で抜ける
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scenes {
    /// 分散和音
    pub arp: f32,
    /// 低音とビート
    pub beat: f32,
    /// 旋律を前に出す
    pub full: f32,
}

/// 筆を下ろすと鳴る音
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TouchLayer {
    pub on: bool,
    pub instrument: Instrument,
    pub volume: f32,
    /// 音の長さ(秒)
    pub secs: f32,
    /// ビートが鳴っている間は、次の16分音符まで待って鳴らす
    pub quantize: bool,
    /// キャンバスの下端の高さ
    pub low: f32,
    /// キャンバスの下端から上端までの音の幅(半音)
    pub range: f32,
}

/// 旋律。勢いがないうちは4小節のうち2小節だけを遠くで歌う
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MelodyLayer {
    pub on: bool,
    pub instrument: Instrument,
    pub volume: f32,
    /// 勢いがないときの音量の割合
    pub far: f32,
}

/// 和音をそっと置く電子ピアノ
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeysLayer {
    pub on: bool,
    pub volume: f32,
    pub secs: f32,
    /// 小節ごとに順に使う刻み
    pub hits: Vec<String>,
}

/// 分散和音
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArpLayer {
    pub on: bool,
    pub volume: f32,
    pub secs: f32,
    /// 和音の `upper` の何番目を鳴らすか(0..3)。1行が1小節で、16分音符16個
    pub notes: Vec<String>,
    /// 筆の速さがここに届くと、裏の16分音符も表と同じ大きさになる。0..1
    pub fast_speed: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BassLayer {
    pub on: bool,
    pub volume: f32,
    /// 和音の `bass` からの半音数。1行が1小節で、16分音符16個
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BeatLayer {
    pub on: bool,
    pub volume: f32,
    /// バスドラムのたびに、ほかの音を沈ませる割合
    pub pump: f32,
    pub kick: Vec<String>,
    pub snare: Vec<String>,
    pub hat: Vec<String>,
}

/// 鳴り続ける和音
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BedLayer {
    pub on: bool,
    pub volume: f32,
    /// 描いていないときの音量の割合
    pub quiet: f32,
    /// 描いておらず、筆の色が暗い・淡いときのこもり具合(Hz)
    pub dark_cutoff: f32,
    /// 勢いよく描き、筆の色が明るく鮮やかなときのこもり具合(Hz)
    pub bright_cutoff: f32,
    /// 描いていないままこの秒数が経つと、曲が消えて遠い音だけになる
    pub silence_secs: f32,
}

/// 乾いた層の声。1枚が1つの声を持つ
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WeaveLayer {
    pub on: bool,
    pub volume: f32,
    /// いちばん下の層の音の長さ(秒)。上の層ほど短い
    pub secs: f32,
    /// 同時に歌う声の数。層がこれより多ければ交代で歌う
    pub together: usize,
    /// 層の主な色 → 楽器。色相がいちばん近いものを使う
    pub instruments: Vec<HueInstrument>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HueInstrument {
    /// 0..1
    pub hue: f32,
    pub instrument: Instrument,
    /// 楽器どうしの大きさをそろえる倍率
    pub level: f32,
}

/// 描いていなくても、長さの違う周期で重なり方を変えながら鳴る遠い音
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DriftLayer {
    pub on: bool,
    pub instrument: Instrument,
    pub volume: f32,
    pub secs: f32,
    pub loops: Vec<DriftLoop>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriftLoop {
    pub beats: u32,
    /// 鳴らすときは、和音の中のいちばん近い音にする
    pub note: f32,
    pub pan: f32,
}

/// 付点8分音符ごとに左右へ返るこだま
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Echo {
    pub volume: f32,
    pub feedback: f32,
}

/// 筆の水 0..1 に応じて dry から wet まで深くなる
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reverb {
    pub dry: f32,
    pub wet: f32,
}

/// 2つの正弦波の周波数変調の音色
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timbre {
    /// 変調波の周波数の比(整数なら澄む)
    pub ratio: f32,
    /// 大きいほど硬く明るい
    pub index: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HueTimbre {
    /// 0..1
    pub hue: f32,
    pub ratio: f32,
    pub index: f32,
}

fn lines<const N: usize>(lines: [&str; N]) -> Vec<String> {
    lines.map(Into::into).into()
}

impl Default for MusicSettings {
    fn default() -> Self {
        let timbre = |hue, ratio, index| HueTimbre { hue, ratio, index };
        let chord = |name: &str, bass, upper| (name.to_string(), Chord { bass, upper });
        Self {
            volume: 0.7,
            bpm: 84.0,
            swing: 0.14,
            chords: BTreeMap::from([
                chord("Dm9", 38.0, [53.0, 57.0, 60.0, 64.0]),
                chord("Fmaj9", 41.0, [52.0, 57.0, 60.0, 67.0]),
                chord("Cmaj9", 36.0, [52.0, 55.0, 59.0, 62.0]),
                chord("G9", 43.0, [53.0, 57.0, 59.0, 62.0]),
                chord("Am9", 45.0, [52.0, 55.0, 59.0, 60.0]),
            ]),
            part_a: Part {
                chords: "Dm9 Dm9 Fmaj9 Fmaj9 Cmaj9 Cmaj9 G9 G9".into(),
                tune: lines([
                    "69 - - 72 - - 76 -",
                    "- - 74 - 72 - - -",
                    "69 - - 72 - - 79 -",
                    "- - 76 - 74 - - -",
                    "67 - - 71 - - 76 -",
                    "- - 74 - 71 - - -",
                    "69 - - 71 - - 74 -",
                    "- - - - 76 - 71 -",
                ]),
            },
            part_b: Part {
                chords: "Fmaj9 Fmaj9 Cmaj9 Cmaj9 Dm9 Dm9 Am9 G9".into(),
                tune: lines([
                    "79 - - 76 - - 72 -",
                    "- - 74 - 76 - - -",
                    "79 - - 76 - - 71 -",
                    "- - 72 - 74 - - -",
                    "77 - - 76 - - 69 -",
                    "- - 72 - 74 - - -",
                    "76 - - 72 - - 71 -",
                    "69 - 71 - 74 - - -",
                ]),
            },
            scenes: Scenes::default(),
            touch: TouchLayer::default(),
            melody: MelodyLayer::default(),
            keys: KeysLayer::default(),
            arp: ArpLayer::default(),
            bass: BassLayer::default(),
            beat: BeatLayer::default(),
            bed: BedLayer::default(),
            weave: WeaveLayer::default(),
            drift: DriftLayer::default(),
            echo: Echo::default(),
            reverb: Reverb::default(),
            remove_cutoff: 700.0,
            timbres: vec![
                timbre(0.02, 2.0, 1.1),
                timbre(0.12, 3.0, 0.9),
                timbre(0.36, 1.0, 1.1),
                timbre(0.6, 2.0, 0.6),
                timbre(0.76, 4.0, 0.5),
                timbre(0.9, 3.0, 0.7),
            ],
            plain_timbre: Timbre {
                ratio: 2.0,
                index: 0.8,
            },
        }
    }
}

impl Default for Scenes {
    fn default() -> Self {
        Self {
            arp: 0.08,
            beat: 0.24,
            full: 0.42,
        }
    }
}

impl Default for TouchLayer {
    fn default() -> Self {
        Self {
            on: true,
            instrument: Instrument::Bell,
            volume: 0.09,
            secs: 2.4,
            quantize: true,
            low: 57.0,
            range: 27.0,
        }
    }
}

impl Default for MelodyLayer {
    fn default() -> Self {
        Self {
            on: true,
            instrument: Instrument::Glass,
            volume: 0.058,
            far: 0.5,
        }
    }
}

impl Default for KeysLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.07,
            secs: 2.2,
            hits: lines(["9...............", "......5........."]),
        }
    }
}

impl Default for ArpLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.115,
            secs: 0.45,
            notes: lines([
                "0 2 1 3 2 . 3 1 0 2 3 . 1 3 2 .",
                "0 2 1 3 2 . 3 1 0 2 3 . 1 3 2 .",
                "0 1 3 2 1 . 2 3 0 1 3 . 2 1 3 .",
                "0 2 1 3 2 . 3 1 2 . 3 1 . 2 3 .",
            ]),
            fast_speed: 0.3,
        }
    }
}

impl Default for BassLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.18,
            notes: lines([
                "0 - - - - . . . . . 0 - - . . .",
                "0 - - - - . . 0 - . 0 - - . 7 -",
            ]),
        }
    }
}

impl Default for BeatLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 1.0,
            pump: 0.42,
            kick: lines(["9.........7.....", "9......5..7....."]),
            snare: lines([
                "....9.......9...",
                "....9.......9...",
                "....9.......9...",
                "....9....2..9..2",
            ]),
            hat: lines(["4293429342934293"]),
        }
    }
}

impl Default for BedLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.6,
            quiet: 0.55,
            dark_cutoff: 480.0,
            bright_cutoff: 2800.0,
            silence_secs: 60.0,
        }
    }
}

impl Default for WeaveLayer {
    fn default() -> Self {
        let of = |hue, instrument, level| HueInstrument {
            hue,
            instrument,
            level,
        };
        Self {
            on: true,
            volume: 0.07,
            secs: 3.6,
            together: 4,
            instruments: vec![
                of(0.02, Instrument::Keys, 1.2),
                of(0.14, Instrument::Bell, 1.0),
                of(0.36, Instrument::Soft, 0.9),
                of(0.6, Instrument::Glass, 0.8),
                of(0.78, Instrument::Soft, 0.9),
                of(0.92, Instrument::Keys, 1.2),
            ],
        }
    }
}

impl Default for DriftLayer {
    fn default() -> Self {
        let note = |beats, note, pan| DriftLoop { beats, note, pan };
        Self {
            on: true,
            instrument: Instrument::Soft,
            volume: 0.022,
            secs: 3.4,
            loops: vec![
                note(7, 69.0, -0.6),
                note(11, 74.0, 0.6),
                note(13, 76.0, 0.1),
            ],
        }
    }
}

impl Default for Echo {
    fn default() -> Self {
        Self {
            volume: 0.5,
            feedback: 0.42,
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self {
            dry: 0.35,
            wet: 0.65,
        }
    }
}

impl MusicSettings {
    /// 手で書いた値を、演奏が壊れない範囲に収める
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let fit = |v: &mut f32, lo: f32, hi: f32, fallback: f32| {
            *v = if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            };
        };
        fit(&mut self.volume, 0.0, 1.0, d.volume);
        fit(&mut self.bpm, 30.0, 240.0, d.bpm);
        fit(&mut self.swing, 0.0, 0.6, d.swing);
        fit(&mut self.scenes.arp, 0.0, 2.0, d.scenes.arp);
        fit(&mut self.scenes.beat, 0.0, 2.0, d.scenes.beat);
        fit(&mut self.scenes.full, 0.0, 2.0, d.scenes.full);
        let (t, dt) = (&mut self.touch, &d.touch);
        fit(&mut t.volume, 0.0, 1.0, dt.volume);
        fit(&mut t.secs, 0.02, 10.0, dt.secs);
        fit(&mut t.low, 24.0, 96.0, dt.low);
        fit(&mut t.range, 0.0, 60.0, dt.range);
        fit(&mut self.melody.volume, 0.0, 1.0, d.melody.volume);
        fit(&mut self.melody.far, 0.0, 1.0, d.melody.far);
        fit(&mut self.keys.volume, 0.0, 1.0, d.keys.volume);
        fit(&mut self.keys.secs, 0.02, 10.0, d.keys.secs);
        fit(&mut self.arp.volume, 0.0, 1.0, d.arp.volume);
        fit(&mut self.arp.secs, 0.02, 10.0, d.arp.secs);
        fit(&mut self.arp.fast_speed, 0.01, 1.0, d.arp.fast_speed);
        fit(&mut self.bass.volume, 0.0, 1.0, d.bass.volume);
        fit(&mut self.beat.volume, 0.0, 2.0, d.beat.volume);
        fit(&mut self.beat.pump, 0.0, 1.0, d.beat.pump);
        let (b, db) = (&mut self.bed, &d.bed);
        fit(&mut b.volume, 0.0, 2.0, db.volume);
        fit(&mut b.quiet, 0.0, 1.0, db.quiet);
        fit(&mut b.dark_cutoff, 40.0, 16000.0, db.dark_cutoff);
        fit(&mut b.bright_cutoff, 40.0, 16000.0, db.bright_cutoff);
        fit(&mut b.silence_secs, 0.0, 1e6, db.silence_secs);
        let (w, dw) = (&mut self.weave, &d.weave);
        fit(&mut w.volume, 0.0, 1.0, dw.volume);
        fit(&mut w.secs, 0.1, 20.0, dw.secs);
        w.together = w.together.clamp(1, 8);
        for i in &mut w.instruments {
            fit(&mut i.hue, 0.0, 1.0, 0.0);
            fit(&mut i.level, 0.0, 4.0, 1.0);
        }
        let (r, dr) = (&mut self.drift, &d.drift);
        fit(&mut r.volume, 0.0, 1.0, dr.volume);
        fit(&mut r.secs, 0.02, 20.0, dr.secs);
        for l in &mut r.loops {
            l.beats = l.beats.max(1);
            fit(&mut l.note, 24.0, 96.0, 69.0);
            fit(&mut l.pan, -1.0, 1.0, 0.0);
        }
        fit(&mut self.echo.volume, 0.0, 1.0, d.echo.volume);
        fit(&mut self.echo.feedback, 0.0, 0.8, d.echo.feedback);
        fit(&mut self.reverb.dry, 0.0, 1.0, d.reverb.dry);
        fit(&mut self.reverb.wet, 0.0, 1.0, d.reverb.wet);
        fit(&mut self.remove_cutoff, 40.0, 16000.0, d.remove_cutoff);
        if self.chords.is_empty() {
            self.chords = d.chords;
        }
        for c in self.chords.values_mut() {
            fit(&mut c.bass, 24.0, 60.0, 38.0);
            for n in &mut c.upper {
                fit(n, 36.0, 84.0, 60.0);
            }
        }
        for t in &mut self.timbres {
            fit(&mut t.hue, 0.0, 1.0, 0.0);
            fit(&mut t.ratio, 0.0, 16.0, 1.0);
            fit(&mut t.index, 0.0, 8.0, 0.0);
        }
        fit(&mut self.plain_timbre.ratio, 0.0, 16.0, 1.0);
        fit(&mut self.plain_timbre.index, 0.0, 8.0, 0.0);
        self
    }

    /// 譜面の書き間違い
    pub fn check(&self) -> Result<(), String> {
        for part in [&self.part_a, &self.part_b] {
            for name in part.chords.split_whitespace() {
                if !self.chords.contains_key(name) {
                    return Err(format!("和音 {name} が chords にありません"));
                }
            }
            let bars = part.chords.split_whitespace().count();
            if bars != PART || part.tune.len() != PART {
                return Err(format!("節の和音と旋律は {PART} 小節にしてください"));
            }
            part.tune.iter().try_for_each(|l| check_notes(l, BAR / 2))?;
        }
        let mut notes = self.arp.notes.iter().chain(&self.bass.notes);
        notes.try_for_each(|l| check_notes(l, BAR))?;
        let b = &self.beat;
        let mut hits = (self.keys.hits.iter())
            .chain(&b.kick)
            .chain(&b.snare)
            .chain(&b.hat);
        hits.try_for_each(|l| check_hits(l, BAR))
    }

    pub(crate) fn part(&self, part: usize) -> &Part {
        [&self.part_a, &self.part_b][part]
    }

    /// `part`(A なら 0)の `bar` 小節目の和音
    pub fn chord(&self, part: usize, bar: usize) -> Chord {
        self.part(part)
            .chords
            .split_whitespace()
            .nth(bar)
            .and_then(|name| self.chords.get(name))
            .or_else(|| self.chords.values().next())
            .copied()
            .unwrap_or(Chord {
                bass: 38.0,
                upper: [53.0, 57.0, 60.0, 64.0],
            })
    }

    /// 淡い色は色相が当てにならないので plain に寄せず、色がある限り色相で選ぶ
    pub fn timbre(&self, color: Option<Hsv>) -> Timbre {
        color
            .and_then(|c| nearest_hue(&self.timbres, c.h, |t| t.hue))
            .map_or(self.plain_timbre, |t| Timbre {
                ratio: t.ratio,
                index: t.index,
            })
    }
}

fn nearest_hue<T>(items: &[T], hue: f32, of: impl Fn(&T) -> f32) -> Option<&T> {
    let gap = |t: &T| {
        let d = (of(t) - hue).abs();
        d.min(1.0 - d)
    };
    items.iter().min_by(|a, b| gap(a).total_cmp(&gap(b)))
}

impl WeaveLayer {
    /// 色がなければ電子ピアノ
    pub fn instrument(&self, color: Option<Hsv>) -> (Instrument, f32) {
        color
            .and_then(|c| nearest_hue(&self.instruments, c.h, |i| i.hue))
            .map_or((Instrument::Keys, 1.0), |i| (i.instrument, i.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rungs_climb_through_the_chord() {
        let c = MusicSettings::default().chord(0, 2);
        let ladder: Vec<f32> = (0..9).map(|i| c.rung(i)).collect();
        assert!(ladder.is_sorted_by(|a, b| a < b));
        assert_eq!(c.rung(4), c.rung(0) + 12.0);
        for n in ladder {
            assert!(c.upper.iter().any(|u| (u - n).rem_euclid(12.0) == 0.0));
        }
        let step = c.nearest(69.0, None);
        assert_eq!(c.rung(step), 69.0);
        assert_ne!(c.nearest(69.0, Some(69.0)), step);
    }

    #[test]
    fn default_score_is_in_d_dorian() {
        let s = MusicSettings::default();
        assert_eq!(s.check(), Ok(()));
        let dorian = [0.0, 2.0, 4.0, 5.0, 7.0, 9.0, 11.0];
        for c in s.chords.values() {
            for n in c.upper.into_iter().chain([c.bass]) {
                assert!(dorian.contains(&n.rem_euclid(12.0)), "{n}");
            }
        }
        for part in [&s.part_a, &s.part_b] {
            for n in part.tune.iter().flat_map(|l| l.split_whitespace()) {
                assert!(
                    n.parse()
                        .is_ok_and(|n: f32| dorian.contains(&n.rem_euclid(12.0)))
                        || n == "-"
                );
            }
        }
    }

    #[test]
    fn mistakes_in_the_score_are_reported() {
        let bad = |edit: fn(&mut MusicSettings)| {
            let mut s = MusicSettings::default();
            edit(&mut s);
            assert!(s.check().is_err());
        };
        bad(|s| s.part_a.chords = s.part_a.chords.replace("G9", "H9"));
        bad(|s| s.part_b.tune[3] = "60 -".into());
        bad(|s| s.beat.kick[0] = "9..".into());
        bad(|s| s.arp.notes[0] = s.arp.notes[0].replace('3', "x"));
    }

    #[test]
    fn hue_wraps_around_red() {
        let s = MusicSettings::default();
        let red = |h| Some(Hsv { h, s: 1.0, v: 1.0 });
        assert_eq!(s.timbre(red(0.99)), s.timbre(red(0.01)));
        assert_eq!(s.timbre(None), s.plain_timbre);
    }

    #[test]
    fn partial_json_is_filled_and_typos_are_refused() {
        let s: MusicSettings = serde_json::from_str(r#"{"bpm":120,"touch":{"range":7}}"#).unwrap();
        assert_eq!((s.bpm, s.touch.range), (120.0, 7.0));
        assert_eq!(s.touch.volume, TouchLayer::default().volume);
        assert!(serde_json::from_str::<MusicSettings>(r#"{"bmp":120}"#).is_err());
    }

    #[test]
    fn broken_values_are_repaired() {
        let s = MusicSettings {
            bpm: 0.0,
            chords: BTreeMap::new(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.bpm, 30.0);
        assert!(!s.chords.is_empty());
        let d = MusicSettings::default();
        assert_eq!(d.clone().sanitized(), d);
    }
}
