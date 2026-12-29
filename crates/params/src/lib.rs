use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

pub const SPLAT_SPACING: f32 = 0.25;

/// 筆跡の縁のセルほど触れる splat が少ない分(弦の長さ ∝ √(1−(u/r)²))を掛け戻すが、縁で発散するので頭打ちにする
pub const CHORD_MAX: f32 = 3.0;

/// 塗る筆の 1 splat の touch = clamp(r − d + 0.5, 0, 1) × min(1/√(1−(u/r)²), CHORD_MAX) を円で積分した面積 ÷ πr²
pub const FOOTPRINT_RATIO: f32 = 1.25;

/// 1回なぞって濡れる帯の幅 ÷ r
pub const CROSS_RATIO: f32 = 2.0;

/// この半径の筆は brush_hold / brush_tip の長さ塗ると半分になる(テクセル)
pub const BRUSH_REF_RADIUS: f32 = 16.0;

pub const BRUSH_RADIUS_MAX: f32 = 256.0;

pub const LINE_RADIUS_MIN: f32 = 1.0;
pub const PEN_RADIUS_MIN: f32 = 0.3;
pub const LINE_RADIUS_MAX: f32 = 64.0;

/// 描いても線が見えず、気づかないまま残るのを防ぐ
pub const PENCIL_OPACITY_MIN: f32 = 0.1;

/// 満タンの筆で乾いた紙を1回なぞった水位の計測値 ÷ brush_water(docs/memo/2026-11-01-brush-exchange.md §6)
pub const SAT_RATIO: f32 = 4.3;
pub const SINGLE_PASS_REACH: f32 = 0.82;

/// 各フィールドの意味は docs/parameters.md。足す手順と 16 バイト整列の保ち方は同 §11。
/// 名前・順序・型は common.wgsl の struct と一致させる(tests/sim_params_layout.rs が検査する)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
#[serde(default)]
pub struct SimParams {
    pub brush_radius: f32,
    pub brush_water: f32,
    pub brush_velocity: f32,
    pub dt: f32,
    pub accel: f32,
    pub damping: f32,
    pub xi: f32,
    pub relax_iters: u32,
    pub vel_max: f32,
    pub display_mode: u32,
    pub display_gain: f32,
    pub wet_expand: f32,
    pub brush_pigment: f32,
    pub deposit_rate: f32,
    pub lift_rate: f32,
    pub evap_rate: f32,
    pub pigment_diffuse: f32,
    pub diffuse_iters: u32,
    pub brush_channel: u32,
    pub pigment_density: f32,
    pub paper_amp: f32,
    pub paper_gran: f32,
    pub paper_wet: f32,
    pub edge_eta: f32,
    pub edge_radius: u32,
    pub pressure_radius: f32,
    pub pressure_water: f32,
    pub pressure_pigment: f32,
    pub pressure_gamma: f32,
    pub dry_shift: f32,
    pub dry_gran: f32,
    pub dry_edge: f32,
    pub rewet_water: f32,
    pub tool: u32,
    pub lift_strength: f32,
    pub compose_mode: u32,
    pub line_mode: u32,
    pub line_eraser: u32,
    pub pencil_radius: f32,
    pub pencil_strength: f32,
    pub pencil_gran: f32,
    pub pen_radius: f32,
    pub pen_strength: f32,
    pub show_pencil: u32,
    pub show_pen: u32,
    pub line_block: f32,
    pub highlight_radius: f32,
    pub highlight_strength: f32,
    pub show_highlight: u32,
    pub active_tiles: u32,
    pub paint_pickup: f32,
    pub brush_exchange: f32,
    pub absorb_rate: f32,
    pub brush_hold: f32,
    pub lift_blot: f32,
    pub brush_tip: f32,
    pub brush_refill_time: f32,
    pub paper_drift: f32,
    pub mix_mottle: f32,
    pub advect_sharp: f32,
    pub wick_bare: f32,
    pub wick_ref: f32,
    pub edge_aa: f32,
    pub pen_smooth: f32,
    pub pencil_eraser_radius: f32,
    pub pen_eraser_radius: f32,
    pub highlight_eraser_radius: f32,
    pub pen_smooth_speed: f32,
    pub pen_tail: f32,
    pub brush_contact: f32,
    pub brush_size_hold: f32,
    /// 制作過程の記録では、この項目ができる前の記録の同じ位置が 0 なので、0 = 前の広がり方のまま
    pub wet_paths: f32,
    pub pencil_red: f32,
    pub pencil_green: f32,
    pub pencil_blue: f32,
    pub pencil_opacity: f32,
    /// 1 = 満タンの筆で塗った水位
    pub flood_level: f32,
    pub damp_slow: f32,
    pub damp_seep: f32,
    #[serde(skip)]
    pub _pad: [f32; 1],
}

impl SimParams {
    /// `pressure_radius` が 0..1 なら splat.wgsl / linesplat.wgsl と同じ式
    pub fn radius_at_base(&self, base: f32, pressure: f32) -> f32 {
        let p = pressure.clamp(0.0, 1.0).powf(self.pressure_gamma.max(0.01));
        let factor = 1.0 + (p - 1.0) * self.pressure_radius.clamp(0.0, 1.0);
        (base * factor).max(0.5)
    }

    /// 粗いと紙が穂先の濡れ具合まで濡れきらず、細い線だけ薄くなるので、下限は 1 テクセルより細かく取る
    pub fn splat_spacing(&self, base: f32, pressure: f32) -> f32 {
        (self.radius_at_base(base, pressure) * SPLAT_SPACING).max(0.25)
    }

    /// linesplat.wgsl の半径の選び方と同じ対応
    pub fn line_radius(&self, mode: u32, eraser: bool) -> f32 {
        match (mode, eraser) {
            (1, false) => self.pen_radius,
            (1, true) => self.pen_eraser_radius,
            (2, false) => self.highlight_radius,
            (2, true) => self.highlight_eraser_radius,
            (_, false) => self.pencil_radius,
            (_, true) => self.pencil_eraser_radius,
        }
    }

    pub fn line_radius_mut(&mut self, mode: u32, eraser: bool) -> &mut f32 {
        match (mode, eraser) {
            (1, false) => &mut self.pen_radius,
            (1, true) => &mut self.pen_eraser_radius,
            (2, false) => &mut self.highlight_radius,
            (2, true) => &mut self.highlight_eraser_radius,
            (_, false) => &mut self.pencil_radius,
            (_, true) => &mut self.pencil_eraser_radius,
        }
    }

    pub fn pencil_rgb(&self) -> [u8; 3] {
        [self.pencil_red, self.pencil_green, self.pencil_blue]
            .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    pub fn set_pencil_rgb(&mut self, rgb: [u8; 3]) {
        [self.pencil_red, self.pencil_green, self.pencil_blue] = rgb.map(|c| f32::from(c) / 255.0);
    }

    pub fn reset_pencil_color(&mut self) {
        self.copy_pencil_color(&Self::default());
    }

    pub fn with_pencil_look_of(mut self, other: &Self) -> Self {
        self.copy_pencil_color(other);
        self.pencil_opacity = other.pencil_opacity;
        self
    }

    fn copy_pencil_color(&mut self, other: &Self) {
        self.pencil_red = other.pencil_red;
        self.pencil_green = other.pencil_green;
        self.pencil_blue = other.pencil_blue;
    }

    /// splat.wgsl の s_p と同じ式
    pub fn paper_wetness(&self, water: f32) -> f32 {
        let w_sat = self.water_at_wetness(1.0);
        if w_sat <= 0.0 {
            return 0.0;
        }
        (water / w_sat).clamp(0.0, 1.0)
    }

    pub fn water_at_wetness(&self, wetness: f32) -> f32 {
        wetness * self.brush_water * SAT_RATIO
    }

    pub fn evaporation_per_step(&self) -> f32 {
        self.paper_wetness(self.evap_rate * self.dt)
    }

    pub fn brush_dose_for(&self, paper_pigment: f32) -> f32 {
        let per_dose = self.brush_pigment * SAT_RATIO * SINGLE_PASS_REACH;
        if per_dose <= 0.0 {
            return 0.0;
        }
        paper_pigment.max(0.0) / per_dose
    }

    pub fn line_radius_range(mode: u32, eraser: bool) -> std::ops::RangeInclusive<f32> {
        let min = match (mode, eraser) {
            (1, false) => PEN_RADIUS_MIN,
            _ => LINE_RADIUS_MIN,
        };
        min..=LINE_RADIUS_MAX
    }

    pub fn line_base_radius(&self) -> f32 {
        self.line_radius(self.line_mode, self.line_eraser == 1)
    }

    /// linesplat.wgsl は筆圧の効きを [0, 1] に丸めないので、効きが負でも半径が基準を超える分を含める。
    /// ペンの最小半径と縁の遷移帯(どちらもレンダ画素で 1 未満)の分として 1 を足す
    pub fn line_reach(&self) -> f32 {
        let factor = (1.0 - self.pressure_radius).max(1.0);
        (self.line_base_radius() * factor).max(1.0) + 1.0
    }

    pub fn radius_at(&self, pressure: f32) -> f32 {
        self.radius_at_base(self.brush_radius, pressure)
    }

    pub fn pigment_left_on_dry_paper(&self, tip_pigment: [f32; 4]) -> [f32; 4] {
        tip_pigment.map(|p| p * self.brush_pigment * SAT_RATIO)
    }

    /// brush.wgsl の capacity と同じ式
    pub fn brush_length(&self, half_length: f32) -> f32 {
        let base = self.brush_radius.max(0.5);
        half_length * (base / BRUSH_REF_RADIUS).powf(self.brush_size_hold.max(0.0))
    }

    /// splat.wgsl の受け渡しと同じ式。乾いた紙では出る水が穂先の濡れ具合に比例するので、濡れ具合に依らない
    pub fn brush_release_max(&self, pressure: f32) -> f32 {
        if self.brush_hold <= 0.0 || self.brush_tip <= 0.0 {
            return 0.0;
        }
        let p = pressure.clamp(0.0, 1.0).powf(self.pressure_gamma.max(0.01));
        let rate = self.brush_exchange * (1.0 + (p - 1.0) * self.pressure_water.clamp(0.0, 1.0));
        let r = self.radius_at(pressure);
        let base = self.brush_radius.max(0.5);
        // 出る水 = rate × s_t × 満タン水位 × 被覆の面積、穂先の容量 = 塗れる長さ × 幅 × 満タン水位 ÷ ln2
        let frac = rate * FOOTPRINT_RATIO * std::f32::consts::PI * r * r * std::f32::consts::LN_2
            / (self.brush_length(self.brush_tip) * CROSS_RATIO * base);
        frac.clamp(0.0, 1.0)
    }
}

impl Default for SimParams {
    fn default() -> Self {
        Self {
            brush_radius: 16.0,
            brush_water: 0.5,
            brush_velocity: 1.0,
            dt: 0.5,
            accel: 1.0,
            damping: 0.02,
            xi: 0.1,
            relax_iters: 16,
            vel_max: 1.0,
            display_mode: 0,
            display_gain: 1.0,
            brush_pigment: 0.11,
            deposit_rate: 0.05,
            // 毛細管モデルでは既存色が新しい塗りへ戻る経路が再浮遊→拡散だけなので、脱着は速めにする
            lift_rate: 0.1,
            // 水量 0.5 の塗りが約1分保つ
            evap_rate: 0.0003,
            // 流れが作った筆の跡を均しきらず、置いた境目は馴染む値
            pigment_diffuse: 0.1,
            diffuse_iters: 12,
            brush_channel: 0,
            pigment_density: 1.0,
            paper_amp: 0.0,
            paper_gran: 0.0,
            paper_wet: 0.0,
            edge_eta: 0.0,
            edge_radius: 4,
            pressure_radius: 1.0,
            pressure_water: 0.0,
            pressure_pigment: 0.0,
            pressure_gamma: 1.0,
            dry_shift: 1.0,
            dry_gran: 0.0,
            dry_edge: 0.4,
            rewet_water: 0.5,
            tool: 0,
            lift_strength: 0.3,
            compose_mode: 1,
            line_mode: 0,
            line_eraser: 0,
            pencil_radius: 8.0,
            pencil_strength: 0.7,
            pencil_gran: 0.5,
            pen_radius: 4.0,
            pen_strength: 0.75,
            show_pencil: 1,
            show_pen: 1,
            line_block: 0.0,
            highlight_radius: 6.0,
            highlight_strength: 0.85,
            show_highlight: 1,
            active_tiles: 1,
            paint_pickup: 0.2,
            brush_exchange: 0.3,
            absorb_rate: 0.5,
            brush_hold: 500.0,
            lift_blot: 0.5,
            brush_tip: 80.0,
            brush_refill_time: 0.05,
            paper_drift: 1.0,
            mix_mottle: 0.3,
            advect_sharp: 1.0,
            // 0.05 では前線が数 px で止まって段が残る。0.2 なら 30〜40px 先まで進み、下の色へ境界なく馴染む
            wet_expand: 0.2,
            wick_bare: 0.0,
            wick_ref: 0.05,
            edge_aa: 1.0,
            pen_smooth: 0.5,
            pencil_eraser_radius: 16.0,
            pen_eraser_radius: 10.0,
            highlight_eraser_radius: 12.0,
            pen_smooth_speed: 0.3,
            pen_tail: 0.5,
            brush_contact: 1.0,
            brush_size_hold: 1.0,
            wet_paths: 1.5,
            pencil_red: 0.42,
            pencil_green: 0.42,
            pencil_blue: 0.44,
            pencil_opacity: 1.0,
            flood_level: 1.0,
            damp_slow: 0.5,
            damp_seep: 1.0,
            _pad: [0.0; 1],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_at_pressure() {
        let mut params = SimParams {
            brush_radius: 20.0,
            pressure_radius: 1.0,
            pressure_gamma: 1.0,
            ..SimParams::default()
        };
        assert_eq!(params.radius_at(1.0), 20.0);
        assert_eq!(params.radius_at(0.5), 10.0);
        params.pressure_radius = 0.0;
        assert_eq!(params.radius_at(0.0), 20.0);
    }

    #[test]
    fn pencil_rgb_survives_roundtrip_and_reset() {
        let mut params = SimParams::default();
        let gray = params.pencil_rgb();
        for rgb in [[0, 0, 0], [70, 150, 230], [255, 255, 255]] {
            params.set_pencil_rgb(rgb);
            assert_eq!(params.pencil_rgb(), rgb);
        }
        params.reset_pencil_color();
        assert_eq!(params, SimParams::default());
        assert_eq!(params.pencil_rgb(), gray);
    }

    #[test]
    fn params_size_aligned() {
        assert_eq!(std::mem::size_of::<SimParams>() % 16, 0);
    }
}
