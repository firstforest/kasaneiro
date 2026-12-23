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
    /// 和音の根音の列(音階の何番目か)。乾かすたびに次へ進む
    pub progression: Vec<i32>,
    pub touch: TouchLayer,
    pub arp: ArpLayer,
    pub bed: BedLayer,
    pub reverb: Reverb,
    /// 削る・消すあいだ、全体をこの周波数(Hz)より上でこもらせる
    pub remove_cutoff: f32,
    /// 筆の色 → 音色。色相がいちばん近いものを使う
    pub timbres: Vec<HueTimbre>,
    /// 線画と、色を含まない筆の音色
    pub plain_timbre: Timbre,
}

/// 筆を下ろすと鳴る音
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TouchLayer {
    pub on: bool,
    pub volume: f32,
    /// 音の長さ(秒)
    pub secs: f32,
    /// すぐ鳴らさず、次の16分音符まで待つ
    pub quantize: bool,
    /// キャンバスの下端から上端までの音の幅(音階の段数)
    pub range: f32,
}

/// 引いている間のアルペジオ
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArpLayer {
    pub on: bool,
    pub volume: f32,
    pub secs: f32,
    /// 筆の高さからのずれ(音階の段数)の繰り返し
    pub pattern: Vec<i32>,
    /// 筆の速さがこれを超えると、8分音符から16分音符になる。0..1
    pub fast_speed: f32,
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
        Self {
            volume: 0.7,
            bpm: 80.0,
            root: 50.0,
            scale: vec![0.0, 2.0, 4.0, 7.0, 9.0],
            progression: vec![0, 3, 1, 4],
            touch: TouchLayer::default(),
            arp: ArpLayer::default(),
            bed: BedLayer::default(),
            reverb: Reverb::default(),
            remove_cutoff: 900.0,
            timbres: vec![
                timbre(0.02, 2.0, 1.6),
                timbre(0.12, 1.0, 0.8),
                timbre(0.38, 4.0, 0.5),
                timbre(0.6, 0.5, 1.0),
                timbre(0.75, 1.5, 0.7),
                timbre(0.9, 3.0, 1.1),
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
            secs: 1.4,
            quantize: false,
            range: 12.0,
        }
    }
}

impl Default for ArpLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.22,
            secs: 0.5,
            pattern: vec![-2, 0, 2, 0, 3, 2, 0, -1],
            fast_speed: 0.35,
        }
    }
}

impl Default for BedLayer {
    fn default() -> Self {
        Self {
            on: true,
            volume: 0.5,
            dark_cutoff: 220.0,
            bright_cutoff: 2800.0,
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self {
            dry: 0.12,
            wet: 0.45,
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
        fit(&mut self.bpm, 20.0, 300.0, d.bpm);
        fit(&mut self.root, 12.0, 96.0, d.root);
        fit(&mut self.touch.volume, 0.0, 1.0, d.touch.volume);
        fit(&mut self.touch.secs, 0.02, 10.0, d.touch.secs);
        fit(&mut self.touch.range, 0.0, 48.0, d.touch.range);
        fit(&mut self.arp.volume, 0.0, 1.0, d.arp.volume);
        fit(&mut self.arp.secs, 0.02, 10.0, d.arp.secs);
        fit(&mut self.arp.fast_speed, 0.0, 1.0, d.arp.fast_speed);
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
        if self.progression.is_empty() {
            self.progression = d.progression;
        }
        if self.arp.pattern.is_empty() {
            self.arp.pattern = d.arp.pattern;
        }
        for n in self.progression.iter_mut().chain(&mut self.arp.pattern) {
            *n = (*n).clamp(-48, 48);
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
        assert_eq!(s.pitch(4), 59.0);
        assert_eq!(s.pitch(5), 62.0);
        assert_eq!(s.pitch(-1), 47.0);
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
            progression: vec![],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(s.bpm, 20.0);
        assert!(!s.scale.is_empty() && !s.progression.is_empty());
        let d = MusicSettings::default();
        assert_eq!(d.clone().sanitized(), d);
    }
}
