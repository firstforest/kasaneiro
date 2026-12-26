//! 混色を替えるときに保つ約束: [`SHADER`] が display の binding 4 と `mix_color(conc, ground, pal)`(sRGB 0..1)、
//! `GROUND_PAPER` / `GROUND_WHITE` / `GROUND_BLACK` を定義する

use pigment::{PAPER_RGB, PIGMENT_COUNT, Palette};

pub const SHADER: &str = "mix_mixbox.wgsl";

pub const GLOBAL_VEC4S: usize = 6;

pub const PIGMENT_VEC4S: usize = PIGMENT_COUNT * 2;

fn latent_pair(z: [f32; mixbox::LATENT_SIZE]) -> [[f32; 4]; 2] {
    [[z[0], z[1], z[2], z[3]], [z[4], z[5], z[6], 0.0]]
}

/// 並びは [`SHADER`] と対: [0],[1] = 紙 / [2],[3] = 白 / [4],[5] = 黒
pub fn global_data() -> [[f32; 4]; GLOBAL_VEC4S] {
    let mut out = [[0.0; 4]; GLOBAL_VEC4S];
    for (pair, rgb) in out.chunks_exact_mut(2).zip([PAPER_RGB, [1.0; 3], [0.0; 3]]) {
        pair.copy_from_slice(&latent_pair(mixbox::float_rgb_to_latent(&rgb)));
    }
    out
}

/// 並びは [`SHADER`] と対: [2i] = 顔料 i の (c0..c3) / [2i+1] = RGB 残差
pub fn palette_data(palette: &Palette) -> [[f32; 4]; PIGMENT_VEC4S] {
    let mut out = [[0.0; 4]; PIGMENT_VEC4S];
    for (pair, pigment) in out.chunks_exact_mut(2).zip(&palette.pigments) {
        pair.copy_from_slice(&latent_pair(mixbox::rgb_to_latent(&pigment.rgb)));
    }
    out
}

pub fn mix_rgb(palette: &Palette, amounts: &[f32; PIGMENT_COUNT]) -> Option<[u8; 3]> {
    let total: f32 = amounts.iter().map(|a| a.max(0.0)).sum();
    if total <= 0.0 {
        return None;
    }
    let mut z = [0.0f32; mixbox::LATENT_SIZE];
    for (pigment, a) in palette.pigments.iter().zip(amounts) {
        let w = a.max(0.0) / total;
        let zi = mixbox::rgb_to_latent(&pigment.rgb);
        for (acc, v) in z.iter_mut().zip(zi) {
            *acc += w * v;
        }
    }
    Some(mixbox::latent_to_rgb(&z))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb_of(pair: &[[f32; 4]]) -> [u8; 3] {
        let [a, b] = [pair[0], pair[1]];
        mixbox::latent_to_rgb(&[a[0], a[1], a[2], a[3], b[0], b[1], b[2]])
    }

    fn assert_close(got: [u8; 3], want: [u8; 3]) {
        assert!(
            got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1),
            "{got:?} != {want:?}"
        );
    }

    #[test]
    fn mix_rgb_of_amounts() {
        let pal = Palette::default_palette();
        assert_eq!(mix_rgb(&pal, &[0.0; 4]), None);
        assert_close(
            mix_rgb(&pal, &[0.0, 2.0, 0.0, 0.0]).unwrap(),
            pal.pigments[1].rgb,
        );
    }

    #[test]
    fn yellow_plus_blue_is_green() {
        let pal = Palette::default_palette();
        let [r, g, b] = mix_rgb(&pal, &[1.0, 1.0, 0.0, 0.0]).unwrap();
        assert!(g > r && g > b, "黄+青が緑でない: {:?}", [r, g, b]);
    }

    #[test]
    fn data_keeps_the_original_colors() {
        let pal = Palette::default_palette();
        for (pair, pigment) in palette_data(&pal).chunks_exact(2).zip(&pal.pigments) {
            assert_close(rgb_of(pair), pigment.rgb);
        }
        let paper = PAPER_RGB.map(|c| (c * 255.0).round() as u8);
        for (pair, want) in global_data().chunks_exact(2).zip([paper, [255; 3], [0; 3]]) {
            assert_close(rgb_of(pair), want);
        }
    }
}
