//! 乾いた層の声。1枚が1つの声を持ち、下の層ほど低くまばらに、上の層ほど高く細かく歌う。

use crate::melody::{BAR, Rng, nearest, same_note};
use crate::settings::{Chord, MusicSettings};
use cue::Hsv;

pub(crate) const MAX_VOICES: usize = 8;
/// 声の交代の単位(小節)
pub(crate) const PHRASE_BARS: usize = 4;
/// 1つの句の8分音符の数
const EIGHTHS: usize = PHRASE_BARS * BAR / 2;
/// 1枚上がるごとに高くなる音階の段数
const RISE: i32 = 2;

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Layer {
    pub color: Option<Hsv>,
    /// 0 なら隠れている
    pub strength: f32,
}

#[derive(Default)]
pub(crate) struct Weave {
    layers: [Layer; MAX_VOICES],
    count: usize,
    /// 下に焼き固めた層がある
    base: bool,
    /// 重なりの枚数が届いたことがある
    known: bool,
    /// 乾かしたばかりで、まだ名乗っていない層
    newcomer: Option<usize>,
    /// 声ごとに最後に歌った段
    last: [Option<i32>; MAX_VOICES],
}

impl Weave {
    pub(crate) fn set_stack(&mut self, count: usize, base: bool) {
        let count = count.min(MAX_VOICES);
        if self.known && count == self.count + 1 {
            self.newcomer = Some(self.count);
        }
        for l in &mut self.layers[count..] {
            *l = Layer::default();
        }
        self.last[count..].fill(None);
        self.known = true;
        self.count = count;
        self.base = base;
    }

    pub(crate) fn set_layer(&mut self, index: usize, layer: Layer) {
        if index < self.count {
            self.layers[index] = layer;
        }
    }

    pub(crate) fn base(&self) -> bool {
        self.base
    }

    pub(crate) fn layer(&self, index: usize) -> Layer {
        self.layers[index]
    }

    pub(crate) fn take_newcomer(&mut self) -> Option<usize> {
        let i = self.newcomer?;
        // 強さは枚数の少し後に届く
        (i >= self.count || self.sounds(i)).then(|| self.newcomer = None)?;
        (i < self.count).then_some(i)
    }

    fn sounds(&self, index: usize) -> bool {
        self.layers[index].strength > 0.0
    }

    /// 同時に歌う声の数
    pub(crate) fn singing(&self, together: usize) -> usize {
        let shown = (0..self.count).filter(|i| self.sounds(*i)).count();
        shown.min(together)
    }

    /// 見えている層が `together` より多ければ、句ごとに1つずつずらして交代する
    pub(crate) fn sings(&self, index: usize, phrase: u64, together: usize) -> bool {
        if index >= self.count || !self.sounds(index) {
            return false;
        }
        let shown = (0..self.count).filter(|i| self.sounds(*i)).count();
        let rank = (0..index).filter(|i| self.sounds(*i)).count();
        (rank + phrase as usize) % shown < together
    }

    /// 句の `eighth` 番目の8分音符で歌う音階の段。歌の形は色と重なりの位置で決まる
    pub(crate) fn sing(
        &mut self,
        index: usize,
        eighth: usize,
        s: &MusicSettings,
        chord: &Chord,
    ) -> Option<i32> {
        let color = self.layers[index].color;
        let shape = color.map_or(0, |c| 1 + (c.h * 24.0) as u32 % 24);
        let mut rng = Rng::new((shape + 1 + index as u32 * 37).wrapping_mul(0x9e37_79b9));
        rng.unit();
        let count = 1 + index / 2;
        let span = EIGHTHS / count;
        for turn in 0..count {
            // 低い声は拍の頭にだけ置く
            let grid = if index < 4 { 3 } else { 1 };
            let mut place = (rng.unit() * (span / grid) as f32) as usize * grid;
            // 句の最後の小節では旋律が休むので、そこで応える
            if turn + 1 == count {
                let bar = BAR / 2;
                place = span - bar + place % bar;
            }
            let step = (rng.unit() * 5.0) as i32 - 2;
            if turn * span + place == eighth {
                return Some(self.lead(index, step, s, chord));
            }
        }
        None
    }

    pub(crate) fn introduce(&mut self, index: usize, s: &MusicSettings, chord: &Chord) -> i32 {
        self.lead(index, 0, s, chord)
    }

    /// 前の音から近い和音の音へ動く。上下の声が鳴らした音は、オクターブ違いも含めて避ける
    fn lead(&mut self, index: usize, step: i32, s: &MusicSettings, chord: &Chord) -> i32 {
        let home = index as i32 * RISE;
        let from = self.last[index].map_or(home, |last| (last + home) / 2);
        let near = [index.wrapping_sub(1), index + 1]
            .map(|i| self.last.get(i).copied().flatten().map(|d| s.pitch(d)));
        let degree = nearest(from + step, s, |d, n| {
            chord.contains(n)
                && near
                    .iter()
                    .flatten()
                    .all(|other| !same_note(*other, s.pitch(d)))
        });
        self.last[index] = Some(degree);
        degree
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

    fn song(w: &mut Weave, index: usize) -> Vec<(usize, i32)> {
        let s = MusicSettings::default();
        let chord = s.chord(0, 0);
        (0..EIGHTHS)
            .filter_map(|e| Some((e, w.sing(index, e, &s, &chord)?)))
            .collect()
    }

    #[test]
    fn upper_layers_are_higher_and_busier() {
        for hue in [0.0, 0.2, 0.45, 0.6, 0.9] {
            let mut w = weave(&[hue; MAX_VOICES]);
            let songs = [0, 4, 7].map(|i| song(&mut w, i));
            assert_eq!((songs[0].len(), songs[2].len()), (1, 4));
            let mean = songs.map(|n| n.iter().map(|x| x.1 as f32).sum::<f32>() / n.len() as f32);
            assert!(mean[0] < mean[1] && mean[1] < mean[2]);
        }
    }

    #[test]
    fn colors_change_the_song() {
        let mut w = weave(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let mut v = weave(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.5]);
        assert_ne!(song(&mut w, 5), song(&mut v, 5));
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
