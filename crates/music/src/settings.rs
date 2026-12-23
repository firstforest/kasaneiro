//! 演奏の設定(`assets/music/*.json`)。省いた欄は既定値、知らない欄はエラーになる。

use crate::melody::same_note;
use cue::Hsv;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MusicSettings {
    /// 全体の音量。0..1
    pub volume: f32,
    /// 1分あたりの4分音符の数。拍子は 6/8 で、拍(付点4分)はこの 2/3 の速さになる
    pub bpm: f32,
    /// 音階のいちばん下の音(MIDI ノート番号。50 = D3)
    pub root: f32,
    /// 1オクターブの中の音(根音からの半音数)
    pub scale: Vec<f32>,
    /// 旋律がふだん避け、弱い所だけ通る音(根音からの半音数)。今の和音にあれば避けない
    pub gaps: Vec<f32>,
    pub chords: BTreeMap<String, Chord>,
    /// 1小節ごとの和音の名前を空白で区切った列。A を2回、B を2回で1曲
    pub part_a: String,
    pub part_b: String,
    /// 1拍の中の3つの8分音符の長さの割合
    pub lilt: [f32; 3],
    /// 旋律の強拍に短い飾りの音を付ける確率
    pub ornaments: f32,
    pub touch: TouchLayer,
    pub melody: MelodyLayer,
    pub drift: DriftLayer,
    pub weave: WeaveLayer,
    pub bed: BedLayer,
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
    /// はじいた弦
    Harp,
    /// 周波数変調の減衰音
    Bell,
    /// 息の混じる笛
    Whistle,
}

/// 根音からの半音数で書いた和音
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chord {
    pub bass: f32,
    pub upper: [f32; 3],
}

impl Chord {
    /// オクターブ違いも同じ音とみなす
    pub fn contains(&self, semitones: f32) -> bool {
        std::iter::once(self.bass)
            .chain(self.upper)
            .any(|n| same_note(n, semitones))
    }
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
    /// 立ち上がり(秒)
    pub attack: f32,
    /// すぐ鳴らさず、次の16分音符まで待つ
    pub quantize: bool,
    /// キャンバスの下端の高さ(音階の段数)
    pub low: f32,
    /// キャンバスの下端から上端までの音の幅(音階の段数)
    pub range: f32,
}

/// 描いている間の旋律。3小節歌い、4小節目は1音で休む
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MelodyLayer {
    pub on: bool,
    pub instrument: Instrument,
    pub volume: f32,
    pub secs: f32,
    pub attack: f32,
    /// 1小節の刻み。1文字が16分音符で、x が鳴る所
    pub slow: String,
    pub normal: String,
    pub fast: String,
    /// 筆の速さがこれを超えると normal の刻みになる。0..1。遅い側へは 0.7 倍を下回ると戻る
    pub normal_speed: f32,
    pub fast_speed: f32,
    /// 筆を止めたり上げたりした後も歌い続ける秒数
    pub tail_secs: f32,
}

/// 描いていなくても、長さの違う周期で重なり方を変えながら鳴る遠い音
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DriftLayer {
    pub on: bool,
    pub instrument: Instrument,
    pub volume: f32,
    pub secs: f32,
    pub attack: f32,
    pub timbre: Timbre,
    pub loops: Vec<DriftLoop>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DriftLoop {
    pub beats: u32,
    /// 根音からの半音数
    pub note: f32,
    pub pan: f32,
}

/// 1拍ごとに左右へ返るこだま
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Echo {
    pub volume: f32,
    pub feedback: f32,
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

/// 鳴り続ける土台
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BedLayer {
    pub on: bool,
    pub volume: f32,
    /// 筆の色が暗い・淡いときのこもり具合(Hz)
    pub dark_cutoff: f32,
    /// 筆の色が明るく鮮やかなときのこもり具合(Hz)
    pub bright_cutoff: f32,
    /// 描いていないときに下がっていく先の音量の割合
    pub idle_level: f32,
    /// 下がりきるまでの小節数
    pub idle_bars: f32,
    /// 描いていないままこの秒数が経つと、土台も消えて遠い音だけになる
    pub silence_secs: f32,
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
    /// 鐘では変調波の周波数の比(整数なら澄む)。弦では大きいほど端をはじいた細い音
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

impl Default for MusicSettings {
    fn default() -> Self {
        let timbre = |hue, ratio, index| HueTimbre { hue, ratio, index };
        let chord = |name: &str, upper| (name.to_string(), Chord { bass: -12.0, upper });
        Self {
            volume: 0.7,
            bpm: 72.0,
            root: 50.0,
            scale: vec![0.0, 2.0, 3.0, 5.0, 7.0, 9.0, 10.0],
            gaps: vec![3.0, 9.0],
            chords: BTreeMap::from([
                chord("D", [7.0, 12.0, 14.0]),
                chord("Dm", [7.0, 12.0, 15.0]),
                chord("C", [10.0, 17.0, 22.0]),
                chord("G", [5.0, 9.0, 12.0]),
            ]),
            part_a: "D D Dm C D D C D".into(),
            part_b: "G G Dm D G Dm C D".into(),
            lilt: [0.37, 0.30, 0.33],
            ornaments: 0.15,
            touch: TouchLayer::default(),
            melody: MelodyLayer::default(),
            drift: DriftLayer::default(),
            weave: WeaveLayer::default(),
            bed: BedLayer::default(),
            echo: Echo::default(),
            reverb: Reverb::default(),
            remove_cutoff: 900.0,
            timbres: vec![
                timbre(0.02, 2.0, 0.8),
                timbre(0.12, 1.0, 0.8),
                timbre(0.38, 3.0, 0.35),
                timbre(0.6, 1.0, 0.35),
                timbre(0.75, 2.0, 0.4),
                timbre(0.9, 3.0, 0.7),
            ],
            plain_timbre: Timbre {
                ratio: 1.0,
                index: 0.3,
            },
        }
    }
}

impl Default for TouchLayer {
    fn default() -> Self {
        Self {
            on: true,
            instrument: Instrument::Harp,
            volume: 0.36,
            secs: 3.2,
            attack: 0.003,
            quantize: false,
            low: 4.0,
            range: 14.0,
        }
    }
}

impl Default for MelodyLayer {
    fn default() -> Self {
        Self {
            on: true,
            instrument: Instrument::Harp,
            volume: 0.28,
            secs: 2.6,
            attack: 0.005,
            slow: "x.....x.....".into(),
            normal: "x...x.x.....".into(),
            fast: "x.x.x.x...x.".into(),
            normal_speed: 0.1,
            fast_speed: 0.35,
            tail_secs: 1.7,
        }
    }
}

impl Default for DriftLayer {
    fn default() -> Self {
        let note = |beats, note, pan| DriftLoop { beats, note, pan };
        Self {
            on: true,
            instrument: Instrument::Whistle,
            volume: 0.028,
            secs: 3.4,
            attack: 0.12,
            timbre: Timbre {
                ratio: 2.0,
                index: 0.5,
            },
            loops: vec![
                note(7, 19.0, -0.6),
                note(11, 24.0, 0.6),
                note(13, 26.0, 0.1),
            ],
        }
    }
}

impl Default for Echo {
    fn default() -> Self {
        Self {
            volume: 0.22,
            feedback: 0.3,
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
            volume: 0.32,
            secs: 4.5,
            together: 4,
            instruments: vec![
                of(0.02, Instrument::Harp, 1.0),
                of(0.14, Instrument::Bell, 0.6),
                of(0.36, Instrument::Whistle, 0.3),
                of(0.6, Instrument::Bell, 0.6),
                of(0.78, Instrument::Whistle, 0.3),
                of(0.92, Instrument::Harp, 1.0),
            ],
        }
    }
}

impl Default for BedLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.42,
            dark_cutoff: 300.0,
            bright_cutoff: 1200.0,
            idle_level: 0.5,
            idle_bars: 8.0,
            silence_secs: 60.0,
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self { dry: 0.2, wet: 0.5 }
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
        fit(&mut self.bpm, 20.0, 300.0, d.bpm);
        fit(&mut self.root, 12.0, 96.0, d.root);
        fit(&mut self.touch.volume, 0.0, 1.0, d.touch.volume);
        fit(&mut self.touch.secs, 0.02, 10.0, d.touch.secs);
        fit(&mut self.touch.range, 0.0, 48.0, d.touch.range);
        fit(&mut self.touch.attack, 0.002, 2.0, d.touch.attack);
        fit(&mut self.touch.low, -14.0, 28.0, d.touch.low);
        for (part, dp) in self.lilt.iter_mut().zip(d.lilt) {
            fit(part, 0.1, 1.0, dp);
        }
        fit(&mut self.ornaments, 0.0, 1.0, d.ornaments);
        let (m, dm) = (&mut self.melody, &d.melody);
        fit(&mut m.volume, 0.0, 1.0, dm.volume);
        fit(&mut m.secs, 0.02, 10.0, dm.secs);
        fit(&mut m.attack, 0.002, 2.0, dm.attack);
        fit(&mut m.normal_speed, 0.0, 1.0, dm.normal_speed);
        fit(&mut m.fast_speed, 0.0, 1.0, dm.fast_speed);
        fit(&mut m.tail_secs, 0.0, 30.0, dm.tail_secs);
        let (r, dr) = (&mut self.drift, &d.drift);
        fit(&mut r.volume, 0.0, 1.0, dr.volume);
        fit(&mut r.secs, 0.02, 20.0, dr.secs);
        fit(&mut r.attack, 0.002, 2.0, dr.attack);
        fit(&mut r.timbre.ratio, 0.0, 16.0, 1.0);
        fit(&mut r.timbre.index, 0.0, 16.0, 0.0);
        for l in &mut r.loops {
            l.beats = l.beats.max(1);
            fit(&mut l.note, -24.0, 48.0, 0.0);
            fit(&mut l.pan, -1.0, 1.0, 0.0);
        }
        let (w, dw) = (&mut self.weave, &d.weave);
        fit(&mut w.volume, 0.0, 1.0, dw.volume);
        fit(&mut w.secs, 0.1, 20.0, dw.secs);
        w.together = w.together.clamp(1, 8);
        for i in &mut w.instruments {
            fit(&mut i.hue, 0.0, 1.0, 0.0);
            fit(&mut i.level, 0.0, 4.0, 1.0);
        }
        fit(&mut self.echo.volume, 0.0, 1.0, d.echo.volume);
        fit(&mut self.echo.feedback, 0.0, 0.8, d.echo.feedback);
        fit(&mut self.bed.idle_level, 0.0, 1.0, d.bed.idle_level);
        fit(&mut self.bed.idle_bars, 0.0, 1000.0, d.bed.idle_bars);
        fit(&mut self.bed.silence_secs, 0.0, 1e6, d.bed.silence_secs);
        fit(&mut self.bed.volume, 0.0, 1.0, d.bed.volume);
        fit(&mut self.bed.dark_cutoff, 40.0, 16000.0, d.bed.dark_cutoff);
        fit(
            &mut self.bed.bright_cutoff,
            40.0,
            16000.0,
            d.bed.bright_cutoff,
        );
        fit(&mut self.reverb.dry, 0.0, 1.0, d.reverb.dry);
        fit(&mut self.reverb.wet, 0.0, 1.0, d.reverb.wet);
        fit(&mut self.remove_cutoff, 40.0, 16000.0, d.remove_cutoff);
        if self.scale.is_empty() {
            self.scale = d.scale;
        }
        for n in &mut self.gaps {
            fit(n, 0.0, 12.0, 0.0);
        }
        for n in &mut self.scale {
            fit(n, 0.0, 12.0, 0.0);
        }
        if self.chords.is_empty() {
            self.chords = d.chords;
        }
        for c in self.chords.values_mut() {
            fit(&mut c.bass, -24.0, 24.0, -12.0);
            for n in &mut c.upper {
                fit(n, -24.0, 36.0, 0.0);
            }
        }
        for t in &mut self.timbres {
            fit(&mut t.hue, 0.0, 1.0, 0.0);
            fit(&mut t.ratio, 0.0, 16.0, 1.0);
            fit(&mut t.index, 0.0, 16.0, 0.0);
        }
        fit(&mut self.plain_timbre.ratio, 0.0, 16.0, 1.0);
        fit(&mut self.plain_timbre.index, 0.0, 16.0, 0.0);
        self
    }

    /// `part`(A なら 0)の `bar` 小節目の和音
    pub fn chord(&self, part: usize, bar: usize) -> Chord {
        let names = [&self.part_a, &self.part_b][part];
        let len = names.split_whitespace().count().max(1);
        names
            .split_whitespace()
            .nth(bar % len)
            .and_then(|name| self.chords.get(name))
            .or_else(|| self.chords.values().next())
            .copied()
            .unwrap_or(Chord {
                bass: -12.0,
                upper: [7.0, 12.0, 14.0],
            })
    }

    /// 和音の列にあって `chords` に無い名前
    pub fn unknown_chord(&self) -> Option<&str> {
        self.part_a
            .split_whitespace()
            .chain(self.part_b.split_whitespace())
            .find(|name| !self.chords.contains_key(*name))
    }

    /// 音階の `degree` 段目の MIDI ノート番号。負なら根音より下
    pub fn pitch(&self, degree: i32) -> f32 {
        let len = self.scale.len() as i32;
        self.root
            + 12.0 * degree.div_euclid(len) as f32
            + self.scale[degree.rem_euclid(len) as usize]
    }

    /// 淡い色は色相が当てにならないので plain に寄せず、色がある限り色相で選ぶ
    pub fn timbre(&self, color: Option<Hsv>) -> Timbre {
        color
            .and_then(|c| {
                self.timbres
                    .iter()
                    .min_by(|a, b| hue_gap(a.hue, c.h).total_cmp(&hue_gap(b.hue, c.h)))
            })
            .map_or(self.plain_timbre, |t| Timbre {
                ratio: t.ratio,
                index: t.index,
            })
    }
}

fn hue_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

impl WeaveLayer {
    /// 色がなければ弦
    pub fn instrument(&self, color: Option<Hsv>) -> (Instrument, f32) {
        color
            .and_then(|c| {
                let gap = |i: &HueInstrument| hue_gap(i.hue, c.h);
                self.instruments
                    .iter()
                    .min_by(|a, b| gap(a).total_cmp(&gap(b)))
            })
            .map_or((Instrument::Harp, 1.0), |i| (i.instrument, i.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_climbs_the_scale_across_octaves() {
        let s = MusicSettings::default();
        assert_eq!(s.pitch(0), 50.0);
        assert_eq!(s.pitch(5), 59.0);
        assert_eq!(s.pitch(7), 62.0);
        assert_eq!(s.pitch(-1), 48.0);
    }

    #[test]
    fn default_chords_stay_in_dorian_and_one_has_the_major_sixth() {
        let s = MusicSettings::default();
        assert_eq!(s.scale, [0.0, 2.0, 3.0, 5.0, 7.0, 9.0, 10.0]);
        for c in s.chords.values() {
            for n in c.upper {
                assert!(s.scale.contains(&n.rem_euclid(12.0)));
            }
        }
        assert!(!s.chord(0, 0).contains(9.0) && s.chord(1, 0).contains(9.0));
        assert_eq!(s.unknown_chord(), None);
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
            scale: vec![],
            chords: BTreeMap::new(),
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.bpm, 20.0);
        assert!(!s.scale.is_empty() && !s.chords.is_empty());
        let d = MusicSettings::default();
        assert_eq!(d.clone().sanitized(), d);
    }
}
