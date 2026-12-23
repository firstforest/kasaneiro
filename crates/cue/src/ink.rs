//! 乾いた層の主な色。層の中身は GPU にしかないので、乾かすまでに塗った筆の色から決める。

use crate::Hsv;
use layers::{LayerStack, MAX_LAYERS};

/// 色相の区切りの数。最後の1つは色味のない色
const HUES: usize = 12;
const BINS: usize = HUES + 1;
/// これより淡い色は色相が当てにならない
const GRAY: f32 = 0.08;

#[derive(Default)]
pub struct LayerInk {
    /// 乾かす前に塗った量と、その区切りで最後に使った色
    wet: [Option<(f32, Hsv)>; BINS],
    /// 添字 = 乾いた層の slot。作品を開いたときなど、塗った色を知らなければ None
    slots: Vec<Option<Hsv>>,
}

impl LayerInk {
    pub fn paint(&mut self, color: Hsv, amount: f32) {
        let bin = if color.s < GRAY {
            HUES
        } else {
            (color.h * HUES as f32).round() as usize % HUES
        };
        let total = self.wet[bin].map_or(0.0, |(a, _)| a);
        self.wet[bin] = Some((total + amount, color));
    }

    pub fn clear_wet(&mut self) {
        self.wet = Default::default();
    }

    /// 塗った色を、いちばん上に積まれた層のものにする
    pub fn bake(&mut self) {
        let main = self
            .wet
            .iter()
            .flatten()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, color)| *color);
        if self.slots.len() < MAX_LAYERS {
            self.slots.push(main);
        }
        self.clear_wet();
    }

    /// 下から `kept` に並ぶ slot の層だけが残り、その順に詰め直された
    pub fn keep(&mut self, kept: &[usize]) {
        self.slots = kept
            .iter()
            .map(|slot| self.slots.get(*slot).copied().flatten())
            .collect();
    }

    /// 別の絵になった
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// 下から `index` 番目の層の主な色。塗った色を知らなければ、その層のパレットの色で代える
    pub fn color(&self, stack: &LayerStack, index: usize) -> Option<Hsv> {
        let slot = stack.get(index)?.slot as usize;
        self.slots.get(slot).copied().flatten().or_else(|| {
            let pigments = &stack.palette_of(index)?.pigments;
            Some(Hsv::from_rgb(pigments[slot % pigments.len()].rgb))
        })
    }

    /// 気付かないうちに層が減っていたら、残りの対応は分からないので忘れる
    pub fn fit(&mut self, stack: &LayerStack) {
        if self.slots.len() > stack.len() {
            self.slots.clear();
        }
        self.slots.resize(stack.len(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pigment::Palette;

    fn hue(h: f32) -> Hsv {
        Hsv { h, s: 0.8, v: 0.8 }
    }

    fn stack(n: usize) -> LayerStack {
        let mut s = LayerStack::default();
        for _ in 0..n {
            s.push_dried(Palette::default_palette()).unwrap();
        }
        s
    }

    #[test]
    fn a_layer_takes_the_color_painted_most() {
        let mut ink = LayerInk::default();
        ink.paint(hue(0.6), 1.0);
        ink.paint(hue(0.1), 0.7);
        ink.paint(hue(0.6), 0.2);
        ink.bake();
        ink.paint(hue(0.1), 0.1);
        ink.bake();
        let s = stack(2);
        assert_eq!(ink.color(&s, 0), Some(hue(0.6)));
        assert_eq!(ink.color(&s, 1), Some(hue(0.1)));
    }

    #[test]
    fn colors_follow_reordering_and_removal() {
        let mut ink = LayerInk::default();
        for h in [0.1, 0.4, 0.7] {
            ink.paint(hue(h), 1.0);
            ink.bake();
        }
        let mut s = stack(3);
        s.swap(0, 2);
        assert_eq!(ink.color(&s, 0), Some(hue(0.7)));
        let kept: Vec<usize> = s.layers()[1..].iter().map(|l| l.slot as usize).collect();
        s.merge_into_base(1).unwrap();
        ink.keep(&kept);
        assert_eq!(ink.color(&s, 0), Some(hue(0.4)));
        assert_eq!(ink.color(&s, 1), Some(hue(0.1)));
    }

    #[test]
    fn unknown_layers_borrow_a_color_from_their_palette() {
        let mut ink = LayerInk::default();
        let s = stack(2);
        ink.fit(&s);
        assert!(ink.color(&s, 1).is_some());
        assert_eq!(ink.color(&s, 2), None);
    }
}
