//! 乾いた層の声。1枚が1つの声を持ち、下の層ほど低くまばらに、上の層ほど高く細かく歌う。

use crate::melody::{BAR, Rng, nearest};
use crate::settings::{Chord, MusicSettings};
use cue::Hsv;

pub const MAX_VOICES: usize = 8;
/// 声の交代の単位(小節)
pub const PHRASE_BARS: usize = 4;
/// 1つの句の8分音符の数
const EIGHTHS: usize = PHRASE_BARS * BAR / 2;
/// 1枚上がるごとに高くなる音階の段数
const RISE: i32 = 2;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Layer {
    pub color: Option<Hsv>,
    /// 0 なら隠れている
    pub strength: f32,
}

#[derive(Default)]
pub struct Weave {
    layers: [Layer; MAX_VOICES],
    count: usize,
    /// 下に焼き固めた層がある
    pub base: bool,
    /// 重なりの枚数が届いたことがある
    known: bool,
    /// 乾かしたばかりで、まだ名乗っていない層
    newcomer: Option<usize>,
}

impl Weave {
    pub fn set_stack(&mut self, count: usize, base: bool) {
        let count = count.min(MAX_VOICES);
        if self.known && count == self.count + 1 {
            self.newcomer = Some(self.count);
        }
        for l in &mut self.layers[count..] {
            *l = Layer::default();
        }
        self.known = true;
        self.count = count;
        self.base = base;
    }

    pub fn set_layer(&mut self, index: usize, layer: Layer) {
        if index < self.count {
            self.layers[index] = layer;
        }
    }

    pub fn layer(&self, index: usize) -> Layer {
        self.layers[index]
    }

    pub fn take_newcomer(&mut self) -> Option<usize> {
        let i = self.newcomer?;
        // 強さは枚数の少し後に届く
        (i >= self.count || self.sounds(i)).then(|| self.newcomer = None)?;
        (i < self.count).then_some(i)
    }

    fn sounds(&self, index: usize) -> bool {
        self.layers[index].strength > 0.0
    }

    /// 同時に歌う声の数
    pub fn singing(&self, together: usize) -> usize {
        let shown = (0..self.count).filter(|i| self.sounds(*i)).count();
        shown.min(together)
    }

    /// 見えている層が `together` より多ければ、句ごとに1つずつずらして交代する
    pub fn sings(&self, index: usize, phrase: u64, together: usize) -> bool {
        if index >= self.count || !self.sounds(index) {
            return false;
        }
        let shown = (0..self.count).filter(|i| self.sounds(*i)).count();
        let rank = (0..index).filter(|i| self.sounds(*i)).count();
        (rank + phrase as usize) % shown < together
    }

    /// 句の `eighth` 番目の8分音符で歌う音階の段。歌の形は色で決まり、重なりの位置で高さと細かさが変わる
    pub fn note(
        &self,
        index: usize,
        eighth: usize,
        s: &MusicSettings,
        chord: &Chord,
    ) -> Option<i32> {
        let color = self.layers[index].color;
        let shape = color.map_or(0, |c| 1 + (c.h * 24.0) as u32 % 24);
        let mut rng = Rng::new((shape + 1).wrapping_mul(0x9e37_79b9));
        rng.unit();
        let count = 1 + index / 2;
        let span = EIGHTHS / count;
        for turn in 0..count {
            // 低い声は拍の頭にだけ置く
            let grid = if index < 4 { 3 } else { 1 };
            let place = (rng.unit() * (span / grid) as f32) as usize * grid;
            let step = (rng.unit() * 5.0) as i32 - 2;
            if turn * span + place == eighth {
                return Some(self.home(index, step, s, chord));
            }
        }
        None
    }

    /// 層の高さの真ん中から `step` 段ずれた、和音の音
    pub fn home(&self, index: usize, step: i32, s: &MusicSettings, chord: &Chord) -> i32 {
        nearest(index as i32 * RISE + step, s, |_, n| chord.contains(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weave(hues: &[f32]) -> Weave {
        let mut w = Weave::default();
        w.set_stack(hues.len(), false);
        for (i, h) in hues.iter().enumerate() {
            let color = Some(Hsv {
                h: *h,
                s: 1.0,
                v: 1.0,
            });
            w.set_layer(
                i,
                Layer {
                    color,
                    strength: 1.0,
                },
            );
        }
        w
    }

    fn song(w: &Weave, index: usize) -> Vec<(usize, i32)> {
        let s = MusicSettings::default();
        let chord = s.chord(0, 0);
        (0..EIGHTHS)
            .filter_map(|e| Some((e, w.note(index, e, &s, &chord)?)))
            .collect()
    }

    #[test]
    fn upper_layers_are_higher_and_busier() {
        for hue in [0.0, 0.2, 0.45, 0.6, 0.9] {
            let w = weave(&[hue; MAX_VOICES]);
            let mean = |i| {
                let n = song(&w, i);
                n.iter().map(|x| x.1 as f32).sum::<f32>() / n.len() as f32
            };
            assert_eq!(song(&w, 0).len(), 1);
            assert_eq!(song(&w, 7).len(), 4);
            assert!(mean(0) < mean(4) && mean(4) < mean(7));
        }
    }

    #[test]
    fn colors_change_the_song() {
        let w = weave(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let v = weave(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.5]);
        assert_ne!(song(&w, 5), song(&v, 5));
    }

    #[test]
    fn many_layers_take_turns_and_hidden_ones_are_silent() {
        let mut w = weave(&[0.1; 6]);
        let mut heard = [0; 6];
        for phrase in 0..6 {
            let who: Vec<usize> = (0..6).filter(|i| w.sings(*i, phrase, 4)).collect();
            assert_eq!(who.len(), 4);
            for i in who {
                heard[i] += 1;
            }
        }
        assert_eq!(heard, [4; 6]);
        w.set_layer(2, Layer::default());
        assert!((0..6).all(|p| !w.sings(2, p, 4)));
        assert_eq!(w.singing(4), 4);
    }

    #[test]
    fn only_a_freshly_dried_layer_introduces_itself() {
        let mut w = weave(&[0.1, 0.2]);
        assert_eq!(w.take_newcomer(), None);
        w.set_stack(3, false);
        assert_eq!(w.take_newcomer(), None);
        w.set_layer(
            2,
            Layer {
                color: None,
                strength: 1.0,
            },
        );
        assert_eq!(w.take_newcomer(), Some(2));
        assert_eq!(w.take_newcomer(), None);
    }
}
