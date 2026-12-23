//! 演奏の設定(`assets/music/*.json`)。省いた欄は既定値、知らない欄はエラーになる。

use cue::Hsv;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MusicSettings {
    /// 全体の音量。0..1
    pub volume: f32,
    /// 1分あたりの拍(4分音符)
    pub bpm: f32,
    /// 音階のいちばん下の音(MIDI ノート番号。50 = D3)
    pub root: f32,
    /// 1オクターブの中の音(根音からの半音数)
    pub scale: Vec<f32>,
    /// 和音の列。先頭から順に進み、最後まで行くと戻る
    pub chords: Vec<Chord>,
    /// この小節数ごとに次の和音へ進む(乾かすと待たずに進む)。0 なら乾かしたときだけ
    pub chord_bars: u32,
    /// 裏の16分音符の遅れ。0.5 で均等、0.66 で3連
    pub swing: f32,
    pub touch: TouchLayer,
    pub melody: MelodyLayer,
    pub drift: DriftLayer,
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
        std::iter::once(self.bass).chain(self.upper).any(|n| {
            let d = (n - semitones).rem_euclid(12.0);
            d.min(12.0 - d) < 0.01
        })
    }
}

/// 筆を下ろすと鳴る音
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TouchLayer {
    pub on: bool,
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

/// 引いている間の旋律。3小節歌い、4小節目は1音で休む
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MelodyLayer {
    pub on: bool,
    pub volume: f32,
    pub secs: f32,
    pub attack: f32,
    /// 1小節の刻み。1文字が16分音符で、x が鳴る所
    pub slow: String,
    pub normal: String,
    pub fast: String,
    /// 筆の速さがこれを超えると normal の刻みになる。0..1
    pub normal_speed: f32,
    /// 筆の速さがこれを超えると fast の刻みになる。0..1
    pub fast_speed: f32,
}

/// 描いていなくても、長さの違う周期で重なり方を変えながら鳴る遠い音
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DriftLayer {
    pub on: bool,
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

/// 付点8分音符ごとに左右へ返るこだま
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Echo {
    pub volume: f32,
    pub feedback: f32,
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
    /// 変調波の周波数の比。整数なら澄み、半端なら鐘に近づく
    pub ratio: f32,
    /// 変調の深さ。大きいほど硬く明るい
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
        let chord = |upper| Chord { bass: -12.0, upper };
        Self {
            volume: 0.7,
            bpm: 72.0,
            root: 50.0,
            scale: vec![0.0, 2.0, 3.0, 5.0, 7.0, 9.0, 10.0],
            chords: vec![
                chord([7.0, 10.0, 15.0]),
                chord([5.0, 9.0, 12.0]),
                chord([5.0, 9.0, 14.0]),
                chord([7.0, 10.0, 14.0]),
            ],
            chord_bars: 8,
            swing: 0.54,
            touch: TouchLayer::default(),
            melody: MelodyLayer::default(),
            drift: DriftLayer::default(),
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
            volume: 0.3,
            secs: 2.2,
            attack: 0.01,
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
            volume: 0.2,
            secs: 1.5,
            attack: 0.02,
            slow: "x.....x.....x...".into(),
            normal: "x..x..x...x..x..".into(),
            fast: "x..x.x.x..x.x.x.".into(),
            normal_speed: 0.1,
            fast_speed: 0.35,
        }
    }
}

impl Default for DriftLayer {
    fn default() -> Self {
        let note = |beats, note, pan| DriftLoop { beats, note, pan };
        Self {
            on: true,
            volume: 0.07,
            secs: 5.0,
            attack: 0.06,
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

impl Default for BedLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.5,
            dark_cutoff: 300.0,
            bright_cutoff: 1200.0,
            idle_level: 0.5,
            idle_bars: 8.0,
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
        fit(&mut self.swing, 0.5, 0.75, d.swing);
        let (m, dm) = (&mut self.melody, &d.melody);
        fit(&mut m.volume, 0.0, 1.0, dm.volume);
        fit(&mut m.secs, 0.02, 10.0, dm.secs);
        fit(&mut m.attack, 0.002, 2.0, dm.attack);
        fit(&mut m.normal_speed, 0.0, 1.0, dm.normal_speed);
        fit(&mut m.fast_speed, 0.0, 1.0, dm.fast_speed);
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
        fit(&mut self.echo.volume, 0.0, 1.0, d.echo.volume);
        fit(&mut self.echo.feedback, 0.0, 0.8, d.echo.feedback);
        fit(&mut self.bed.idle_level, 0.0, 1.0, d.bed.idle_level);
        fit(&mut self.bed.idle_bars, 0.0, 1000.0, d.bed.idle_bars);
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
        for n in &mut self.scale {
            fit(n, 0.0, 12.0, 0.0);
        }
        if self.chords.is_empty() {
            self.chords = d.chords;
        }
        for c in &mut self.chords {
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

    /// 音階の `degree` 段目の MIDI ノート番号。負なら根音より下
    pub fn pitch(&self, degree: i32) -> f32 {
        let len = self.scale.len() as i32;
        self.root
            + 12.0 * degree.div_euclid(len) as f32
            + self.scale[degree.rem_euclid(len) as usize]
    }

    /// 淡い色は色相が当てにならないので plain に寄せず、色がある限り色相で選ぶ
    pub fn timbre(&self, color: Option<Hsv>) -> Timbre {
        let around = |a: f32, b: f32| {
            let d = (a - b).abs();
            d.min(1.0 - d)
        };
        color
            .and_then(|c| {
                self.timbres
                    .iter()
                    .min_by(|a, b| around(a.hue, c.h).total_cmp(&around(b.hue, c.h)))
            })
            .map_or(self.plain_timbre, |t| Timbre {
                ratio: t.ratio,
                index: t.index,
            })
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
        for c in &s.chords {
            for n in c.upper {
                assert!(s.scale.contains(&n.rem_euclid(12.0)));
            }
        }
        assert!(!s.chords[0].contains(9.0) && s.chords[1].contains(9.0));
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
            chords: vec![],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.bpm, 20.0);
        assert!(!s.scale.is_empty() && !s.chords.is_empty());
        let d = MusicSettings::default();
        assert_eq!(d.clone().sanitized(), d);
    }
}
