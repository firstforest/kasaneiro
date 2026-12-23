//! 顔料とパレットのデータ、物性の uniform。色の計算は `mix` が持つ。

/// 浮遊/沈着テクスチャの rgba チャンネル数と一致
pub const PIGMENT_COUNT: usize = 4;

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
    pub mobility: f32,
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

#[cfg(test)]
mod tests {
    use super::*;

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
