//! 顔料パレット定義と mixbox 混色。
//!
//! **mixbox クレートの呼び出しはこのファイルに隔離する**(CC BY-NC のため商用化時に差し替える。docs/design.md §3.1)。
//! CPU では sRGB → latent の変換だけを行い、latent → RGB は display.wgsl が多項式で行う。

/// 浮遊/沈着テクスチャの rgba チャンネル数と一致
pub const PIGMENT_COUNT: usize = 4;

/// 1パレット分の顔料 latent の vec4 数: 顔料4種 × 2(c0..c3 / RGB残差)。
/// GPU の latents uniform は「グローバル光学 + パレット数 × このブロック」
pub const PIGMENT_LATENTS: usize = PIGMENT_COUNT * 2;

/// パレットに依存しないグローバル光学 latent の vec4 数: 紙色 × 2 + 白 × 2 + 黒 × 2。
/// 白・黒は KM 合成で層の R_w / R_b を得る基準色(crates/km/src/lib.rs)。
pub const GLOBAL_LATENTS: usize = 6;

/// sRGB 0..1
pub const PAPER_RGB: [f32; 3] = [0.96, 0.95, 0.91];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pigment {
    pub name: String,
    /// sRGB 0..255
    pub rgb: [u8; 3],
    /// 密度 ρ: 沈着(吸着)の速さ。transfer.wgsl の deposit の倍率。
    /// SimParams の `pigment_density`(表示の被覆率カーブ)とは別概念
    pub density: f32,
    /// ステイニング力 ω ∈ [0,1]: 剥がれにくさ。脱着・リフトが (1−ω) で抑えられる
    pub staining: f32,
    /// 粒状感 γ ∈ [0,1]: 紙ハイトへの反応。高いほど凹部に沈着し凸部で剥がれる
    pub granulation: f32,
    /// 粒の細かさ μ: 顔料拡散の倍率(>1 で遠くまで運ばれ、<1 でその場に残る)。μ の差が分離色を生む。
    /// diffuse.wgsl が per-channel で流束に掛け、安定上限 0.2 はチャンネルごとにクランプ。
    /// mobility のない JSON は default 1.0 で読む
    #[serde(default = "default_mobility")]
    pub mobility: f32,
}

fn default_mobility() -> f32 {
    1.0
}

impl Pigment {
    fn new(
        name: &str,
        rgb: [u8; 3],
        density: f32,
        staining: f32,
        granulation: f32,
        mobility: f32,
    ) -> Self {
        Self {
            name: name.to_owned(),
            rgb,
            density,
            staining,
            granulation,
            mobility,
        }
    }
}

/// スロットは浮遊/沈着テクスチャの rgba チャンネルと 1:1。
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Palette {
    pub pigments: [Pigment; PIGMENT_COUNT],
}

impl Palette {
    /// 黄+青=緑の確認はスロット 0 と 1 で行う(テストが依存)。
    /// ρ/ω/γ は Curtis 論文の顔料表と実際の水彩の性質(handprint 等)を参照した代表値
    pub fn default_palette() -> Self {
        Self {
            pigments: [
                Pigment::new("ハンザイエロー", [252, 211, 0], 1.0, 0.5, 0.1, 1.0),
                Pigment::new("フタロブルー", [13, 27, 68], 0.8, 0.9, 0.05, 1.2),
                Pigment::new("キナクリドンマゼンタ", [128, 2, 46], 0.9, 0.85, 0.05, 1.1),
                // フタロとの μ・ω の対比が分離色・リフトの見た目差の前提(テストが依存)
                Pigment::new("バーントシェンナ", [123, 72, 0], 1.3, 0.2, 0.8, 0.3),
            ],
        }
    }

    /// display.wgsl のパレットスロット用。[2i] = 顔料 i の (c0..c3) / [2i+1] = RGB 残差(w は 0)
    pub fn pigment_latents(&self) -> [[f32; 4]; PIGMENT_LATENTS] {
        let mut out = [[0.0; 4]; PIGMENT_LATENTS];
        for (i, pigment) in self.pigments.iter().enumerate() {
            let z = mixbox::rgb_to_latent(&pigment.rgb);
            out[i * 2] = [z[0], z[1], z[2], z[3]];
            out[i * 2 + 1] = [z[4], z[5], z[6], 0.0];
        }
        out
    }

    /// 筆の中身の表示色。display.wgsl と同じく latent を量の比で線形混合する
    pub fn mix_rgb(&self, amounts: &[f32; PIGMENT_COUNT]) -> Option<[u8; 3]> {
        let total: f32 = amounts.iter().map(|a| a.max(0.0)).sum();
        if total <= 0.0 {
            return None;
        }
        let mut z = [0.0f32; mixbox::LATENT_SIZE];
        for (pigment, a) in self.pigments.iter().zip(amounts) {
            let w = a.max(0.0) / total;
            let zi = mixbox::rgb_to_latent(&pigment.rgb);
            for (acc, v) in z.iter_mut().zip(zi) {
                *acc += w * v;
            }
        }
        Some(mixbox::latent_to_rgb(&z))
    }

    /// common.wgsl の binding 9(`array<vec4f, 4>`)用。[i] = 顔料 i の (ρ, ω, γ, μ)。
    /// 手書き JSON に備えて ρ・μ ≥ 0(負だと吸着・拡散が逆向き)、ω・γ ∈ [0,1]、NaN → 0 に収める
    pub fn physics_uniform(&self) -> [[f32; 4]; PIGMENT_COUNT] {
        let non_neg = |v: f32| if v.is_nan() { 0.0 } else { v.max(0.0) };
        let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        let mut out = [[0.0; 4]; PIGMENT_COUNT];
        for (i, p) in self.pigments.iter().enumerate() {
            out[i] = [
                non_neg(p.density),
                unit(p.staining),
                unit(p.granulation),
                non_neg(p.mobility),
            ];
        }
        out
    }
}

/// display.wgsl の latents 先頭 [`GLOBAL_LATENTS`] vec4: [0],[1] = 紙 / [2],[3] = 白 / [4],[5] = 黒
pub fn global_latents() -> [[f32; 4]; GLOBAL_LATENTS] {
    let mut out = [[0.0; 4]; GLOBAL_LATENTS];
    let mut put = |base: usize, rgb: &[f32; 3]| {
        let z = mixbox::float_rgb_to_latent(rgb);
        out[base] = [z[0], z[1], z[2], z[3]];
        out[base + 1] = [z[4], z[5], z[6], 0.0];
    };
    put(0, &PAPER_RGB);
    put(2, &[1.0, 1.0, 1.0]);
    put(4, &[0.0, 0.0, 0.0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ここが緑なら GPU 側が濁る原因は display.wgsl の多項式移植に絞れる
    #[test]
    fn yellow_plus_blue_is_green() {
        let pal = Palette::default_palette();
        let mix = mixbox::lerp(&pal.pigments[0].rgb, &pal.pigments[1].rgb, 0.5);
        let [r, g, b] = mix;
        assert!(
            g > r && g > b,
            "黄+青の混色が緑になっていません: rgb = {mix:?}"
        );
    }

    #[test]
    fn mix_rgb_of_amounts() {
        let pal = Palette::default_palette();
        assert_eq!(pal.mix_rgb(&[0.0; 4]), None);
        let blue = pal.mix_rgb(&[0.0, 2.0, 0.0, 0.0]).unwrap();
        for (got, want) in blue.iter().zip(pal.pigments[1].rgb) {
            assert!((*got as i32 - want as i32).abs() <= 1);
        }
        let [r, g, b] = pal.mix_rgb(&[1.0, 1.0, 0.0, 0.0]).unwrap();
        assert!(g > r && g > b, "黄+青が緑でない: {:?}", [r, g, b]);
    }

    #[test]
    fn physics_in_range() {
        let pal = Palette::default_palette();
        let phys = pal.physics_uniform();
        for (i, p) in pal.pigments.iter().enumerate() {
            assert!(p.density > 0.0, "{} の密度が非正です", p.name);
            assert!(
                (0.0..=1.0).contains(&p.staining),
                "{} の ω が範囲外です",
                p.name
            );
            assert!(
                (0.0..=1.0).contains(&p.granulation),
                "{} の γ が範囲外です",
                p.name
            );
            assert!(p.mobility > 0.0, "{} の μ が非正です", p.name);
            assert_eq!(phys[i], [p.density, p.staining, p.granulation, p.mobility]);
        }
        assert!(
            pal.pigments[1].staining > pal.pigments[3].staining,
            "フタロブルーはバーントシェンナよりステイニングが強いはず"
        );
        assert!(
            pal.pigments[1].mobility > pal.pigments[3].mobility,
            "フタロブルーはバーントシェンナより粒が細かい(拡散が速い)はず"
        );
    }

    #[test]
    fn pigment_json_without_mobility_defaults_to_one() {
        let json =
            r#"{"name":"旧顔料","rgb":[1,2,3],"density":1.0,"staining":0.5,"granulation":0.1}"#;
        let p: Pigment = serde_json::from_str(json).expect("旧形式の顔料 JSON が読めません");
        assert_eq!(p.mobility, 1.0);
    }

    #[test]
    fn latent_roundtrip() {
        let pal = Palette::default_palette();
        let latents = pal.pigment_latents();
        for (i, pigment) in pal.pigments.iter().enumerate() {
            let z = [
                latents[i * 2][0],
                latents[i * 2][1],
                latents[i * 2][2],
                latents[i * 2][3],
                latents[i * 2 + 1][0],
                latents[i * 2 + 1][1],
                latents[i * 2 + 1][2],
            ];
            let rgb = mixbox::latent_to_rgb(&z);
            for c in 0..3 {
                assert!(
                    (rgb[c] as i32 - pigment.rgb[c] as i32).abs() <= 1,
                    "{} の latent 復元がずれています: {:?} != {:?}",
                    pigment.name,
                    rgb,
                    pigment.rgb
                );
            }
        }
    }

    #[test]
    fn global_paper_roundtrip() {
        let g = global_latents();
        let z = [
            g[0][0], g[0][1], g[0][2], g[0][3], g[1][0], g[1][1], g[1][2],
        ];
        let rgb = mixbox::latent_to_rgb(&z);
        for c in 0..3 {
            let expect = (PAPER_RGB[c] * 255.0).round() as i32;
            assert!(
                (rgb[c] as i32 - expect).abs() <= 1,
                "紙色 latent の復元がずれています: {rgb:?}"
            );
        }
    }

    #[test]
    fn physics_uniform_clamps_out_of_range() {
        let mut pal = Palette::default_palette();
        let ok = pal.physics_uniform();
        pal.pigments[0].density = -1.0;
        pal.pigments[0].staining = 1.5;
        pal.pigments[0].granulation = -0.2;
        pal.pigments[0].mobility = f32::NAN;
        let u = pal.physics_uniform();
        assert_eq!(u[0], [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(u[1..], ok[1..]);
        for (p, row) in Palette::default_palette().pigments.iter().zip(ok) {
            assert_eq!(row, [p.density, p.staining, p.granulation, p.mobility]);
        }
    }
}
