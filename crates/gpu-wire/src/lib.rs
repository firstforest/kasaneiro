//! GPU へ送るデータのレイアウト(WGSL の struct と同じ並び)と、仕様のモデルからの組み立て。

use brush::Splat;
use brush::load::{BrushLoad, Chamber};
use bytemuck::{Pod, Zeroable};
use canvas::{CanvasSpec, View};
use layers::{DriedLayer, MAX_LAYERS};
use lineart::LineTransform;
use params::SimParams;

/// latents uniform が持つパレット枠数。dried スロット 0..MAX_LAYERS は乾かした瞬間のパレットを固定し、
/// 末尾の `LIVE_PALETTE` は編集のたびに書き替える
pub const PALETTE_SLOTS: usize = MAX_LAYERS + 1;

pub const LIVE_PALETTE: usize = MAX_LAYERS;

/// latents uniform の vec4 の個数(グローバル光学 + パレット枠)
pub const LATENT_TOTAL: usize = pigment::GLOBAL_LATENTS + PALETTE_SLOTS * pigment::PIGMENT_LATENTS;

/// 下地テクスチャのスライス数(0 = 乗算の透過率の積 / 1 = KM 反射率)
pub const BASE_SLICES: usize = 2;

/// 1フレームで GPU に送る splat の上限(storage buffer の固定長)。
/// 1回のポインタ移動の補間数はキャンバス対角 / 最小間隔 0.5(2048² で約 5800)以下なので通常は届かない
pub const MAX_SPLATS: usize = 8192;

/// splat storage buffer の先頭 16 バイト
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SplatHeader {
    /// splat 数(splat.wgsl / linesplat.wgsl が読む)
    pub count: u32,
    /// 流体へ流す splat 数(tilescan.wgsl のブラシ近傍判定が読む)。線画ツールのフレームは 0
    /// (splat は線画テクスチャにだけ描かれ、流体のタイルを立てる必要がない)
    pub fluid_count: u32,
    /// brush.wgsl が腹から穂先へ補充する時間(秒。前回の brush パスからの経過)
    pub brush_dt: f32,
    /// 線画パスの dispatch 原点(レンダ格子の 8×8 workgroup 単位。下位 16bit = x / 上位 16bit = y)。
    /// linesplat.wgsl が global_invocation_id に足す。[`LineDispatch::packed_origin`]
    pub line_origin: u32,
}

/// 線画パス(linesplat.wgsl)の dispatch 範囲。レンダ格子を 8×8 の workgroup で数える
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDispatch {
    pub origin: [u32; 2],
    pub groups: [u32; 2],
}

impl LineDispatch {
    /// linesplat.wgsl の @workgroup_size の1辺
    pub const WORKGROUP: u32 = 8;

    pub fn full(spec: &CanvasSpec) -> Self {
        Self {
            origin: [0, 0],
            groups: [
                spec.render_width.div_ceil(Self::WORKGROUP),
                spec.render_height.div_ceil(Self::WORKGROUP),
            ],
        }
    }

    /// `splats` の足跡(位置 ± [`SimParams::line_reach`])を覆うレンダ格子の範囲。
    /// 足跡の外の画素は linesplat.wgsl で値が変わらないので、この範囲だけ回せば全面と同じ線になる。
    /// splat が無いか足跡がキャンバスの外なら None
    pub fn covering(spec: &CanvasSpec, params: &SimParams, splats: &[Splat]) -> Option<Self> {
        let reach = params.line_reach();
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for s in splats {
            for a in 0..2 {
                lo[a] = lo[a].min(s.pos[a] - reach);
                hi[a] = hi[a].max(s.pos[a] + reach);
            }
        }
        if splats.is_empty() || !(lo[0] <= hi[0] && lo[1] <= hi[1]) {
            return None;
        }
        let scale = spec.render_scale();
        let size = [spec.render_width, spec.render_height];
        let mut origin = [0; 2];
        let mut groups = [0; 2];
        for a in 0..2 {
            // 画素 i の中心はシミュ座標 (i + 0.5) / scale。1画素の余白を足して端の丸めを吸収する
            let first = ((lo[a] * scale).floor() - 1.0).max(0.0);
            let last = ((hi[a] * scale).ceil() + 1.0).min(size[a] as f32);
            if first >= last {
                return None;
            }
            let g0 = first as u32 / Self::WORKGROUP;
            let g1 = (last as u32).div_ceil(Self::WORKGROUP);
            origin[a] = g0;
            groups[a] = g1 - g0;
        }
        Some(Self { origin, groups })
    }

    /// [`SplatHeader::line_origin`] に書く値
    pub fn packed_origin(&self) -> u32 {
        self.origin[0] | (self.origin[1] << 16)
    }

    /// キャンバスの外なら None
    fn covering_pixels(spec: &CanvasSpec, lo: [f32; 2], hi: [f32; 2]) -> Option<Self> {
        let size = [spec.render_width, spec.render_height];
        let mut origin = [0; 2];
        let mut groups = [0; 2];
        for a in 0..2 {
            let first = lo[a].floor().max(0.0);
            let last = hi[a].ceil().min(size[a] as f32);
            if first >= last {
                return None;
            }
            let g0 = first as u32 / Self::WORKGROUP;
            let g1 = (last as u32).div_ceil(Self::WORKGROUP);
            origin[a] = g0;
            groups[a] = g1 - g0;
        }
        Some(Self { origin, groups })
    }
}

/// linexform.wgsl の storage buffer(48 バイト)。矩形はレンダ格子の画素の座標
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LineTransformHeader {
    pub src: [f32; 4],
    pub dst: [f32; 4],
    /// dispatch の左上の画素。linexform.wgsl が global_invocation_id に足す
    pub origin: [u32; 2],
    /// 回転角の (cos, sin)
    pub rot: [f32; 2],
}

fn rotated_corners(dst: &[f32; 4], rot: [f32; 2]) -> [[f32; 2]; 4] {
    let center = [(dst[0] + dst[2]) * 0.5, (dst[1] + dst[3]) * 0.5];
    let half = [(dst[2] - dst[0]) * 0.5, (dst[3] - dst[1]) * 0.5];
    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[sx, sy]: [f32; 2]| {
        let (x, y) = (sx * half[0], sy * half[1]);
        [
            center[0] + x * rot[0] - y * rot[1],
            center[1] + x * rot[1] + y * rot[0],
        ]
    })
}

/// linexform.wgsl に渡すヘッダと dispatch 範囲(src と、回した dst を覆う範囲)。
/// どちらかの矩形が潰れているか、範囲がキャンバスの外なら None(絵は変わらない)
pub fn transform_dispatch(
    t: &LineTransform,
    spec: &CanvasSpec,
) -> Option<(LineTransformHeader, LineDispatch)> {
    let (src, dst) = t.pixel_rects(spec);
    let valid = |r: &[f32; 4]| r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1];
    if !valid(&src) || !valid(&dst) {
        return None;
    }
    if !t.angle.is_finite() {
        return None;
    }
    // 回さない変形は cos = 1・sin = 0 ちょうどにして、画素の座標を誤差なく写す
    let rot = if t.angle == 0.0 {
        [1.0, 0.0]
    } else {
        [t.angle.cos(), t.angle.sin()]
    };
    let (mut lo, mut hi) = ([src[0], src[1]], [src[2], src[3]]);
    for corner in rotated_corners(&dst, rot) {
        for a in 0..2 {
            lo[a] = lo[a].min(corner[a]);
            hi[a] = hi[a].max(corner[a]);
        }
    }
    let range = LineDispatch::covering_pixels(spec, lo, hi)?;
    let header = LineTransformHeader {
        src,
        dst,
        origin: range.origin.map(|g| g * LineDispatch::WORKGROUP),
        rot,
    };
    Some((header, range))
}

/// brush.wgsl / splat.wgsl の `Brush` と同レイアウト(64 バイト)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct BrushState {
    pub tip_water: f32,
    pub _pad0: [f32; 3],
    pub tip_pigment: [f32; 4],
    pub belly_water: f32,
    pub _pad1: [f32; 3],
    pub belly_pigment: [f32; 4],
}

impl From<BrushLoad> for BrushState {
    fn from(load: BrushLoad) -> Self {
        let tip = load.tip();
        Self {
            tip_water: tip.water,
            _pad0: [0.0; 3],
            tip_pigment: tip.pigment,
            belly_water: load.water,
            _pad1: [0.0; 3],
            belly_pigment: load.pigment,
        }
    }
}

impl From<BrushState> for BrushLoad {
    fn from(state: BrushState) -> Self {
        Self::from_chambers(
            Chamber {
                water: state.tip_water,
                pigment: state.tip_pigment,
            },
            Chamber {
                water: state.belly_water,
                pigment: state.belly_pigment,
            },
        )
    }
}

/// display.wgsl の LayerUniform と同レイアウト(16 + MAX_LAYERS×8 バイト)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LayerUniform {
    pub count: u32,
    /// bit k = 下から k 番目のレイヤーの可視性
    pub visible_mask: u32,
    /// 1 = 合成を紙ではなく下地テクスチャから始める
    pub has_base: u32,
    /// 0 = params.compose_mode に従う / 1 = 乗算 / 2 = KM(下地の統合で両方式を焼き分ける)
    pub force_mode: u32,
    /// order[k] = 下から k 番目のレイヤーのスロット番号
    pub order: [u32; MAX_LAYERS],
    /// density[k] = 下から k 番目のレイヤーの濃度倍率
    pub density: [f32; MAX_LAYERS],
}

impl LayerUniform {
    /// `layers` を下から順に合成する。`force_mode` は同名欄
    pub fn new(layers: &[DriedLayer], has_base: bool, force_mode: u32) -> Self {
        let mut uniform = Self {
            count: layers.len().min(MAX_LAYERS) as u32,
            visible_mask: 0,
            has_base: has_base as u32,
            force_mode,
            order: [0; MAX_LAYERS],
            density: [1.0; MAX_LAYERS],
        };
        for (k, layer) in layers.iter().take(MAX_LAYERS).enumerate() {
            uniform.order[k] = layer.slot;
            uniform.density[k] = layer.density;
            if layer.visible {
                uniform.visible_mask |= 1 << k;
            }
        }
        uniform
    }
}

/// display.wgsl の ViewUniform と同レイアウト(32 バイト)。
/// 画面 uv → キャンバス uv の写像 canvas_uv = center + S⁻¹·R(θ)·S·(uv − 0.5)·span を display へ渡す。
/// S = diag(aspect, 1)(uv を縦横同じ尺度の空間へ写す。長方形のキャンバス枠は縦横比が
/// キャンバスと同じなので、この空間で回すと回転がせん断にならない)。
/// SimParams とは分けて display 専用 uniform にしている(プリセット・記録を汚さない)。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ViewUniform {
    /// 画面中心(uv=0.5,0.5)に来るキャンバス uv(0..1)
    pub center: [f32; 2],
    /// 1/zoom(キャンバス uv 単位)。1.0 で全体、小さいほど拡大
    pub span: f32,
    /// 画面中心まわりの回転 θ の cos/sin
    pub cos_t: f32,
    pub sin_t: f32,
    /// 横 ÷ 縦(シミュ格子)
    pub aspect: f32,
    pub _pad: [f32; 2],
}

impl Default for ViewUniform {
    fn default() -> Self {
        Self {
            center: [0.5, 0.5],
            span: 1.0,
            cos_t: 1.0,
            sin_t: 0.0,
            aspect: 1.0,
            _pad: [0.0; 2],
        }
    }
}

impl From<&View> for ViewUniform {
    fn from(view: &View) -> Self {
        let (sin_t, cos_t) = view.angle().sin_cos();
        Self {
            center: view.center().to_array(),
            span: 1.0 / view.zoom(),
            cos_t,
            sin_t,
            aspect: view.aspect(),
            _pad: [0.0; 2],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splat_header_layout() {
        assert_eq!(std::mem::size_of::<SplatHeader>(), 16);
        assert_eq!(std::mem::offset_of!(SplatHeader, line_origin), 12);
    }

    #[test]
    fn line_dispatch_covers_footprint() {
        let spec = CanvasSpec {
            width: 768,
            height: 1088,
            render_width: 1152,
            render_height: 1632,
        };
        let params = SimParams {
            line_mode: 1,
            pen_radius: 4.0,
            ..SimParams::default()
        };
        let splats = [
            Splat::new([100.0, 200.0], [1.0, 0.0], 1.0),
            Splat::new([140.0, 210.0], [1.0, 0.0], 1.0),
        ];
        let d = LineDispatch::covering(&spec, &params, &splats).unwrap();
        let w = LineDispatch::WORKGROUP;
        let reach = params.line_reach();
        let (x0, y0) = (d.origin[0] * w, d.origin[1] * w);
        let (x1, y1) = (x0 + d.groups[0] * w, y0 + d.groups[1] * w);
        assert!(x0 as f32 <= (100.0 - reach) * 1.5 && x1 as f32 >= (140.0 + reach) * 1.5);
        assert!(y0 as f32 <= (200.0 - reach) * 1.5 && y1 as f32 >= (210.0 + reach) * 1.5);
        assert_eq!(d.packed_origin(), d.origin[0] | d.origin[1] << 16);

        let edge = LineDispatch::covering(&spec, &params, &[Splat::new([0.0, 0.0], [0.0; 2], 1.0)])
            .unwrap();
        assert_eq!(edge.origin, [0, 0]);
        let outside = Splat::new([-50.0, 10.0], [0.0; 2], 1.0);
        assert_eq!(LineDispatch::covering(&spec, &params, &[outside]), None);
        assert_eq!(LineDispatch::covering(&spec, &params, &[]), None);
        let full = LineDispatch::full(&spec);
        assert_eq!(full.groups, [144, 204]);
    }

    #[test]
    fn line_transform_dispatch() {
        let spec = CanvasSpec::square(512);
        let t = LineTransform {
            src: [100.0, 100.0, 140.0, 140.0],
            dst: [300.0, 20.0, 380.0, 100.0],
            angle: 0.0,
        };
        let (header, range) = transform_dispatch(&t, &spec).unwrap();
        assert_eq!(range.origin, [12, 2]);
        assert_eq!(range.groups, [36, 16]);
        assert_eq!(header.origin, [96, 16]);
        assert_eq!(header.src, t.src);
        assert_eq!(header.dst, t.dst);
        assert_eq!(header.rot, [1.0, 0.0]);

        // dst の対角(80√2 ≒ 113)の幅まで広がる
        let turned = LineTransform {
            angle: std::f32::consts::FRAC_PI_4,
            ..t
        };
        let (header, range) = transform_dispatch(&turned, &spec).unwrap();
        assert!((header.rot[0] - header.rot[1]).abs() < 1e-6);
        assert_eq!(range.origin, [12, 0]);
        assert_eq!(range.groups, [38, 18]);

        let flat = LineTransform {
            src: [100.0, 100.0, 100.2, 140.0],
            ..t
        };
        assert_eq!(transform_dispatch(&flat, &spec), None);
        let outside = LineTransform {
            src: [600.0, 600.0, 640.0, 640.0],
            dst: [700.0, 600.0, 740.0, 640.0],
            angle: 0.0,
        };
        assert_eq!(transform_dispatch(&outside, &spec), None);
    }

    #[test]
    fn gpu_state_roundtrip() {
        let mut load = BrushLoad::standard(2);
        load.take_pigment(0, 0.5);
        assert_eq!(std::mem::size_of::<BrushState>(), 64);
        assert_eq!(BrushLoad::from(BrushState::from(load)), load);
    }
}
