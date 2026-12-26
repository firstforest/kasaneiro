use cue::Hsv;
use layers::{LayerStack, MAX_LAYERS};

const HUES: usize = 12;
const BINS: usize = HUES + 1;
const MIN_SATURATION_WITH_RELIABLE_HUE: f32 = 0.08;

#[derive(Default)]
pub struct LayerInk {
    wet: [Option<(f32, Hsv)>; BINS],
    color_by_slot: Vec<Option<Hsv>>,
}

impl LayerInk {
    pub fn paint(&mut self, color: Hsv, amount: f32) {
        let bin = if color.s < MIN_SATURATION_WITH_RELIABLE_HUE {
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

    pub fn bake(&mut self) {
        let main = self
            .wet
            .iter()
            .flatten()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, color)| *color);
        if self.color_by_slot.len() < MAX_LAYERS {
            self.color_by_slot.push(main);
        }
        self.clear_wet();
    }

    pub fn keep(&mut self, kept: &[usize]) {
        self.color_by_slot = kept
            .iter()
            .map(|slot| self.color_by_slot.get(*slot).copied().flatten())
            .collect();
    }

    pub fn forget(&mut self) {
        *self = Self::default();
    }

    pub fn color(&self, stack: &LayerStack, index: usize) -> Option<Hsv> {
        let slot = stack.get(index)?.slot as usize;
        self.color_by_slot.get(slot).copied().flatten().or_else(|| {
            let pigments = &stack.palette_of(index)?.pigments;
            Some(Hsv::from_rgb(pigments[slot % pigments.len()].rgb))
        })
    }

    pub fn forget_if_layers_shrank(&mut self, stack: &LayerStack) {
        if self.color_by_slot.len() > stack.len() {
            self.color_by_slot.clear();
        }
        self.color_by_slot.resize(stack.len(), None);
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
        ink.forget_if_layers_shrank(&s);
        assert!(ink.color(&s, 1).is_some());
        assert_eq!(ink.color(&s, 2), None);
    }
}
