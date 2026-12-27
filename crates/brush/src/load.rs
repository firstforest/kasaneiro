//! 水 1 = 満タン、顔料 1 = 満タンの水に標準の1回分を溶かした量。濃さ = 顔料の合計 ÷ 水。
//! 中身の正典は GPU の筆バッファ(`gpu_wire::BrushState`)で、CPU は [`BrushFrame`] で置き換えと予測を渡す

use crate::splat::Splat;
use params::SimParams;
use serde::{Deserialize, Serialize};

pub const TAKE_DOSE: f32 = 1.0;
pub const TAKE_DOSE_PER_SEC: f32 = 1.0;
/// 水 0 の筆は乾いた紙に色を出せない
pub const TAKE_MIN_WATER: f32 = WIPE_MIN_WATER;
pub const RICH_PIGMENT: f32 = 4.0;
pub const TAKE_RICH_DOSE_PER_SEC: f32 = 4.0;
pub const PIGMENT_MAX: f32 = 12.0;
pub const PICK_CLICK_SECS: f32 = 0.25;
pub const DIP_PIGMENT_KEEP: f32 = 0.5;
pub const DIP_TAU_SECS: f32 = 0.25;
pub const WIPE_WATER_KEEP: f32 = 0.5;
pub const WIPE_TAU_SECS: f32 = 0.5;
/// これより乾かすと紙へほとんど出なくなり、濃さだけが際限なく上がる
pub const WIPE_MIN_WATER: f32 = 0.1;
/// 水に浸し続ければ必ず透明になるよう、これを下回ったら 0 に切る
pub const CLEAN_EPS: f32 = 0.02;
/// ほぼ空の室で濃さ(顔料 ÷ 水)が跳ねないよう、これ以下は濃さ 0 として表示する
pub const FEED_MIN_WATER: f32 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chamber {
    pub water: f32,
    pub pigment: [f32; 4],
}

impl Chamber {
    const EMPTY: Self = Self {
        water: 0.0,
        pigment: [0.0; 4],
    };

    pub fn pigment_total(&self) -> f32 {
        self.pigment.iter().sum()
    }

    pub fn concentration(&self) -> f32 {
        if self.water <= FEED_MIN_WATER {
            0.0
        } else {
            self.pigment_total() / self.water
        }
    }

    fn take_pigment(&mut self, channel: u32, amount: f32) {
        let mut add = [0.0; 4];
        add[channel.min(3) as usize] = amount.max(0.0);
        self.add_pigment(add);
    }

    fn add_pigment(&mut self, add: [f32; 4]) {
        for (p, a) in self.pigment.iter_mut().zip(add) {
            *p += a;
        }
        self.water = self.water.max(TAKE_MIN_WATER);
        let total = self.pigment_total();
        if total > PIGMENT_MAX {
            let k = PIGMENT_MAX / total;
            for p in &mut self.pigment {
                *p *= k;
            }
        }
    }

    fn dip_water(&mut self, keep: f32) {
        self.water = 1.0;
        let keep = keep.clamp(0.0, 1.0);
        for p in &mut self.pigment {
            *p *= keep;
        }
        if self.pigment_total() < CLEAN_EPS {
            self.pigment = [0.0; 4];
        }
    }

    fn wipe(&mut self, keep: f32) {
        if self.water > WIPE_MIN_WATER {
            self.water = (self.water * keep.clamp(0.0, 1.0)).max(WIPE_MIN_WATER);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrushLoad {
    pub water: f32,
    pub pigment: [f32; 4],
    /// None = 腹と同じ(穂先の無い JSON もこれとして読む)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip: Option<Chamber>,
}

impl Default for BrushLoad {
    fn default() -> Self {
        Self::empty()
    }
}

impl BrushLoad {
    pub fn empty() -> Self {
        Self::uniform(Chamber::EMPTY)
    }

    pub fn water_only() -> Self {
        Self::uniform(Chamber {
            water: 1.0,
            pigment: [0.0; 4],
        })
    }

    pub fn uniform(chamber: Chamber) -> Self {
        Self::from_chambers(chamber, chamber)
    }

    pub fn from_chambers(tip: Chamber, belly: Chamber) -> Self {
        Self {
            water: belly.water,
            pigment: belly.pigment,
            tip: (tip != belly).then_some(tip),
        }
    }

    pub fn standard(channel: u32) -> Self {
        let mut load = Self::water_only();
        load.take_pigment(channel, TAKE_DOSE);
        load
    }

    pub fn belly(&self) -> Chamber {
        Chamber {
            water: self.water,
            pigment: self.pigment,
        }
    }

    pub fn tip(&self) -> Chamber {
        self.tip.unwrap_or(self.belly())
    }

    pub fn pigment_total(&self) -> f32 {
        self.belly().pigment_total()
    }

    pub fn concentration(&self) -> f32 {
        self.tip().concentration()
    }

    /// 補充は次に塗るフレームまで進まないので、塗り終えた穂先は減ったまま読み戻される。
    /// brush.wgsl の補充と同じ式で、十分に時間が経ったときの穂先を返す
    pub fn tip_after_refill(&self, params: &SimParams) -> Chamber {
        let (mut tip, belly) = (self.tip(), self.belly());
        let gap = belly.water - tip.water;
        let capacity_sum = params.brush_tip + params.brush_hold;
        if gap <= 0.0
            || params.brush_tip <= 0.0
            || params.brush_hold <= 0.0
            || params.brush_refill_time <= 0.0
        {
            return tip;
        }
        let water = gap * params.brush_hold / capacity_sum;
        tip.water += water;
        for (t, b) in tip.pigment.iter_mut().zip(belly.pigment) {
            *t += water * b / belly.water;
        }
        tip
    }

    pub fn water_left(&self) -> f32 {
        self.tip().water.max(self.water).clamp(0.0, 1.0)
    }

    fn each(&mut self, op: impl Fn(&mut Chamber)) {
        let (mut tip, mut belly) = (self.tip(), self.belly());
        op(&mut tip);
        op(&mut belly);
        *self = Self::from_chambers(tip, belly);
    }

    pub fn take_pigment(&mut self, channel: u32, amount: f32) {
        self.each(|c| c.take_pigment(channel, amount));
    }

    pub fn take_mix(&mut self, ratio: [f32; 4], amount: f32) {
        let sum: f32 = ratio.iter().map(|r| r.max(0.0)).sum();
        if sum <= 0.0 {
            return;
        }
        let total = amount.max(0.0);
        let add = ratio.map(|r| total * r.max(0.0) / sum);
        self.each(|c| c.add_pigment(add));
    }

    pub fn dose_while_held(&self, dt: f32) -> f32 {
        let per_sec = if self.pigment_total() < RICH_PIGMENT {
            TAKE_DOSE_PER_SEC
        } else {
            TAKE_RICH_DOSE_PER_SEC
        };
        per_sec * dt.max(0.0)
    }

    pub fn picked_dose_while_held(&self, held_secs: f32, dt: f32) -> f32 {
        if held_secs <= PICK_CLICK_SECS {
            0.0
        } else {
            self.dose_while_held(dt)
        }
    }

    pub fn fill_water_to(&mut self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        self.each(|c| c.water = c.water.max(level));
    }

    pub fn clear_pigment(&mut self) {
        self.each(|c| c.pigment = [0.0; 4]);
    }

    pub fn dip_water(&mut self, keep: f32) {
        self.each(|c| c.dip_water(keep));
    }

    pub fn dip_keep(dt: f32) -> f32 {
        (-dt.max(0.0) / DIP_TAU_SECS).exp()
    }

    pub fn wipe(&mut self, keep: f32) {
        self.each(|c| c.wipe(keep));
    }

    pub fn wipe_keep(dt: f32) -> f32 {
        (-dt.max(0.0) / WIPE_TAU_SECS).exp()
    }

    pub fn wash(&mut self) {
        *self = Self::empty();
    }
}

pub const CHUNK_MIN_SCALE: f32 = 0.9;

pub const MAX_BRUSH_CHUNKS: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushFrame {
    pub set: Option<BrushLoad>,
    pub scale: f32,
    pub chunks: u32,
    pub dt: f32,
}

impl Default for BrushFrame {
    fn default() -> Self {
        Self {
            set: None,
            scale: 1.0,
            chunks: 0,
            dt: 0.0,
        }
    }
}

impl BrushFrame {
    pub fn set_load(&mut self, load: BrushLoad) {
        *self = Self {
            set: Some(load),
            dt: self.dt,
            ..Self::default()
        };
    }

    /// 予測は乾いた紙・補充なし(穂先が最も減る場合)なので、塊の中で穂先に残っている以上を出すことはない。
    /// GPU は塊ごとに穂先を確定させてから次の塊を置く
    pub fn drag(&mut self, splats: &mut [Splat], params: &SimParams) {
        for s in splats {
            if self.chunks == 0 {
                self.chunks = 1;
            } else if self.scale < CHUNK_MIN_SCALE {
                self.chunks += 1;
                self.scale = 1.0;
                s.chunk = 1.0;
            }
            s.scale = self.scale;
            self.scale *= 1.0 - params.brush_release_max(s.pressure);
        }
    }
}

pub fn count_chunks(splats: &[Splat]) -> usize {
    1 + splats.iter().skip(1).filter(|s| s.starts_chunk()).count()
}

/// まとめた塊は長いので、splat ごとに減らすと塊の間隔で濃淡が並ぶ。塊で出る合計を変えずに均等に割り振る
pub fn merge_chunks_to_limit(splats: &mut [Splat], params: &SimParams) {
    let before = count_chunks(splats);
    let after = before.min(MAX_BRUSH_CHUNKS as usize);
    let merged_into = |chunk: usize| chunk * after / before;
    let mut chunk = 0;
    for s in splats.iter_mut().skip(1).filter(|s| s.starts_chunk()) {
        chunk += 1;
        if merged_into(chunk) == merged_into(chunk - 1) {
            s.chunk = 0.0;
        }
    }
    for chunk in splats.chunk_by_mut(|_, next| !next.starts_chunk()) {
        spread_release_evenly(chunk, params);
    }
}

fn spread_release_evenly(chunk: &mut [Splat], params: &SimParams) {
    let releases = chunk.iter().map(|s| params.brush_release_max(s.pressure));
    let (sum, left) = releases.fold((0.0, 1.0), |(sum, left), release| {
        (sum + release, left * (1.0 - release))
    });
    let scale = if sum > 0.0 { (1.0 - left) / sum } else { 1.0 };
    for s in chunk {
        s.scale = scale;
    }
}

/// brush パスは塗るツールで splat があるフレームにしか走らないので、それ以外のフレームの刻みも溜めて次にまとめて渡す
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BrushClock {
    ticks: u32,
}

impl BrushClock {
    /// それ以上待っても穂先はほぼ揃っている
    pub const MAX_TICKS: u32 = 120;

    pub fn tick(&mut self, ticks: u32) {
        self.ticks = self.ticks.saturating_add(ticks);
    }

    pub fn take(&mut self) -> f32 {
        let dt = self.ticks.min(Self::MAX_TICKS) as f32 / 60.0;
        self.ticks = 0;
        dt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_is_one_dose_of_one_color() {
        let load = BrushLoad::standard(2);
        assert_eq!(load.water, 1.0);
        assert_eq!(load.pigment, [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(load.concentration(), 1.0);
    }

    #[test]
    fn tip_refills_from_belly_only_when_belly_is_wetter() {
        let params = SimParams {
            brush_tip: 100.0,
            brush_hold: 300.0,
            ..SimParams::default()
        };
        let chamber = |water, blue| Chamber {
            water,
            pigment: [0.0, blue, 0.0, 0.0],
        };
        let refilled = |tip, belly| BrushLoad::from_chambers(tip, belly).tip_after_refill(&params);
        let tip = refilled(chamber(0.4, 0.4), chamber(0.8, 1.6));
        assert!((tip.water - 0.7).abs() < 1e-6, "{tip:?}");
        assert!((tip.pigment[1] - 1.0).abs() < 1e-6, "{tip:?}");
        let soaked = chamber(0.4, 0.2);
        assert_eq!(refilled(soaked, chamber(0.0, 0.0)), soaked);
    }

    #[test]
    fn water_left_counts_water_soaked_up_by_tip() {
        let chamber = |water| Chamber {
            water,
            pigment: [0.0; 4],
        };
        let left = |tip, belly| BrushLoad::from_chambers(chamber(tip), chamber(belly)).water_left();
        assert_eq!(left(0.2, 0.7), 0.7);
        assert_eq!(left(0.4, 0.0), 0.4);
        assert_eq!(left(0.0, 0.0), 0.0);
    }

    #[test]
    fn take_and_dip_change_concentration() {
        let mut load = BrushLoad::standard(1);
        load.take_pigment(1, 1.0);
        assert_eq!(load.concentration(), 2.0);
        load.dip_water(DIP_PIGMENT_KEEP);
        assert_eq!(load.concentration(), 1.0);
    }

    #[test]
    fn two_colors_mix_in_brush() {
        let mut load = BrushLoad::standard(1);
        load.take_pigment(3, 1.0);
        assert_eq!(load.pigment, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn take_mix_splits_one_dose_by_ratio() {
        let mut load = BrushLoad::water_only();
        load.take_mix([0.0, 0.3, 0.0, 0.1], TAKE_DOSE);
        assert_eq!(load.water, 1.0);
        assert!((load.pigment[1] - 0.75).abs() < 1e-6);
        assert!((load.pigment[3] - 0.25).abs() < 1e-6);
        assert!((load.concentration() - 1.0).abs() < 1e-6);
        assert_eq!(load.tip, None);

        let before = load;
        load.take_mix([0.0; 4], TAKE_DOSE);
        assert_eq!(load, before);
    }

    #[test]
    fn take_keeps_water() {
        let mut load = BrushLoad::standard(1);
        load.wipe(WIPE_WATER_KEEP);
        load.clear_pigment();
        load.take_pigment(2, TAKE_DOSE);
        assert_eq!(load.water, 0.5);
        assert_eq!(load.pigment, [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(load.concentration(), 2.0);

        let mut empty = BrushLoad::empty();
        empty.take_pigment(0, TAKE_DOSE);
        assert_eq!(empty.water, TAKE_MIN_WATER);

        let mut picked = BrushLoad::empty();
        picked.take_mix([1.0, 1.0, 0.0, 0.0], TAKE_DOSE);
        assert_eq!(picked.water, TAKE_MIN_WATER);
        assert_eq!(picked.pigment, [0.5, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn fill_water_only_raises() {
        let mut load = BrushLoad::standard(0);
        load.wipe(WIPE_WATER_KEEP);
        load.fill_water_to(0.8);
        assert_eq!(load.water, 0.8);
        assert_eq!(load.tip().water, 0.8);
        load.fill_water_to(0.3);
        assert_eq!(load.water, 0.8);
        load.fill_water_to(2.0);
        assert_eq!(load.water, 1.0);
        assert_eq!(load.pigment, [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn pigment_is_capped() {
        let mut load = BrushLoad::standard(0);
        load.take_pigment(1, 2.0 * PIGMENT_MAX);
        assert!((load.pigment_total() - PIGMENT_MAX).abs() < 1e-5);
        assert!(load.pigment[1] > load.pigment[0]);
    }

    fn seconds_held_until(target: f32) -> f32 {
        let mut load = BrushLoad::standard(0);
        let mut frames = 0;
        while load.pigment_total() < target - 1e-3 {
            load.take_mix([1.0, 0.0, 1.0, 0.0], load.dose_while_held(1.0 / 60.0));
            frames += 1;
            assert!(frames < 6000, "{target} 回分まで濃くならない");
        }
        frames as f32 / 60.0
    }

    #[test]
    fn holding_reaches_rich_load_at_steady_pace_then_faster() {
        assert!((seconds_held_until(RICH_PIGMENT) - 3.0).abs() < 0.1);
        assert!((seconds_held_until(PIGMENT_MAX) - 5.0).abs() < 0.1);
    }

    #[test]
    fn short_press_of_eyedropper_adds_nothing() {
        let load = BrushLoad::standard(0);
        assert_eq!(load.picked_dose_while_held(0.24, 1.0 / 60.0), 0.0);
        assert!(load.picked_dose_while_held(0.26, 1.0 / 60.0) > 0.0);
    }

    #[test]
    fn long_dip_cleans_completely() {
        let mut load = BrushLoad::standard(0);
        load.take_pigment(0, PIGMENT_MAX);
        load.dip_water(DIP_PIGMENT_KEEP);
        for _ in 0..90 {
            load.dip_water(BrushLoad::dip_keep(1.0 / 60.0));
        }
        assert_eq!(load.pigment, [0.0; 4]);
        assert_eq!(load.water, 1.0);
    }

    #[test]
    fn wipe_removes_water_and_keeps_pigment() {
        let mut load = BrushLoad::standard(1);
        load.wipe(WIPE_WATER_KEEP);
        assert_eq!(load.water, 0.5);
        assert_eq!(load.pigment, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(load.concentration(), 2.0);
        for _ in 0..600 {
            load.wipe(BrushLoad::wipe_keep(1.0 / 60.0));
        }
        assert_eq!(load.water, WIPE_MIN_WATER);
        assert_eq!(load.pigment, [0.0, 1.0, 0.0, 0.0]);

        let mut empty = BrushLoad::empty();
        empty.wipe(WIPE_WATER_KEEP);
        assert_eq!(empty, BrushLoad::empty());
    }

    #[test]
    fn wash_empties_then_dip_gives_water_only() {
        let mut load = BrushLoad::standard(2);
        load.wash();
        assert_eq!(load, BrushLoad::empty());
        assert_eq!(load.concentration(), 0.0);
        load.dip_water(DIP_PIGMENT_KEEP);
        assert_eq!(load, BrushLoad::water_only());
    }

    #[test]
    fn drag_predicts_dry_paper_release() {
        let params = SimParams::default();
        let f = params.brush_release_max(1.0);
        assert!(f > 0.0 && f < 0.1, "1 splat の減り {f}");
        let mut splats = vec![Splat::new([0.0, 0.0], [0.0, 0.0], 1.0); 2];
        let mut frame = BrushFrame::default();
        frame.drag(&mut splats, &params);
        assert_eq!(splats[0].scale, 1.0);
        assert!((splats[1].scale - (1.0 - f)).abs() < 1e-6);
        assert!((frame.scale - (1.0 - f).powi(2)).abs() < 1e-6);
        assert_eq!(frame.chunks, 1);
        assert!(splats.iter().all(|s| s.chunk == 0.0));
    }

    #[test]
    fn prediction_is_upper_bound_of_tip() {
        let params = SimParams::default();
        let spacing = params.radius_at(1.0) * params::SPLAT_SPACING;
        let n = (params.brush_length(params.brush_tip) / spacing) as i32;
        let left = (1.0 - params.brush_release_max(1.0)).powi(n);
        assert!(left < 0.5, "予測 {left}");
    }

    #[test]
    fn thick_brush_releases_smaller_fraction() {
        let thin = SimParams::default();
        let thick = SimParams {
            brush_radius: thin.brush_radius * 4.0,
            ..thin
        };
        assert!((thick.brush_length(thick.brush_tip) - 4.0 * thin.brush_tip).abs() < 1e-3);
        // 1 splat の減り ∝ r² / (長さ × r) なので、長さが r に比例すると太さによらない
        let (a, b) = (thin.brush_release_max(1.0), thick.brush_release_max(1.0));
        assert!((a - b).abs() < 1e-4, "細い {a} / 太い {b}");
    }

    #[test]
    fn drag_splits_into_chunks() {
        let params = SimParams {
            brush_radius: 62.0,
            brush_size_hold: 0.0,
            ..SimParams::default()
        };
        let f = params.brush_release_max(1.0);
        assert!(
            1.0 - f < CHUNK_MIN_SCALE,
            "塗れる長さが太さによらない太い筆は1 splat で塊を切る: {f}"
        );
        let mut splats = vec![Splat::new([0.0, 0.0], [0.0, 0.0], 1.0); 40];
        let mut frame = BrushFrame::default();
        frame.drag(&mut splats[..3], &params);
        frame.drag(&mut splats[3..], &params);
        assert_eq!(frame.chunks, 40);
        assert_eq!(count_chunks(&splats), 40);
        assert!(splats.iter().all(|s| s.scale == 1.0));
        assert!(!splats[0].starts_chunk());
    }

    fn dragged(splat_count: usize, params: &SimParams) -> Vec<Splat> {
        let mut splats = vec![Splat::new([0.0, 0.0], [0.0, 0.0], 1.0); splat_count];
        BrushFrame::default().drag(&mut splats, params);
        splats
    }

    #[test]
    fn merged_chunks_share_a_long_frame_evenly() {
        let params = SimParams::default();
        let mut splats = dragged(1000, &params);
        assert!(count_chunks(&splats) > MAX_BRUSH_CHUNKS as usize);
        merge_chunks_to_limit(&mut splats, &params);
        assert_eq!(count_chunks(&splats), MAX_BRUSH_CHUNKS as usize);

        let heads = (0..splats.len()).filter(|&i| i == 0 || splats[i].starts_chunk());
        let heads: Vec<usize> = heads.chain([splats.len()]).collect();
        let longest_even = splats.len().div_ceil(MAX_BRUSH_CHUNKS as usize) + 2;
        for pair in heads.windows(2) {
            assert!(pair[1] - pair[0] <= longest_even, "{pair:?}");
        }
    }

    #[test]
    fn merged_chunk_releases_the_same_amount_evenly() {
        let params = SimParams::default();
        let release = params.brush_release_max(1.0);
        let mut splats = dragged(1000, &params);
        merge_chunks_to_limit(&mut splats, &params);
        for chunk in splats.chunk_by(|_, next| !next.starts_chunk()) {
            assert!(chunk.iter().all(|s| s.scale == chunk[0].scale));
            let released: f32 = chunk.iter().map(|s| s.scale * release).sum();
            let left = (1.0 - release).powi(chunk.len() as i32);
            assert!((released - (1.0 - left)).abs() < 1e-4, "{released}");
        }

        let endless = SimParams {
            brush_hold: 0.0,
            ..params
        };
        merge_chunks_to_limit(&mut splats, &endless);
        assert!(splats.iter().all(|s| s.scale == 1.0));
    }

    #[test]
    fn hold_zero_never_depletes() {
        let params = SimParams {
            brush_hold: 0.0,
            ..SimParams::default()
        };
        let mut splats = vec![Splat::new([0.0, 0.0], [0.0, 0.0], 1.0); 2];
        let mut frame = BrushFrame::default();
        frame.drag(&mut splats, &params);
        assert_eq!(frame.scale, 1.0);
    }

    #[test]
    fn set_load_resets_frame() {
        let mut frame = BrushFrame::default();
        frame.drag(
            &mut [Splat::new([0.0, 0.0], [0.0, 0.0], 1.0)],
            &SimParams::default(),
        );
        assert!(frame.scale < 1.0);
        frame.set_load(BrushLoad::standard(1));
        assert_eq!(frame.scale, 1.0);
        assert_eq!(frame.set, Some(BrushLoad::standard(1)));
    }

    #[test]
    fn operations_apply_to_both_chambers() {
        let dirty_tip = Chamber {
            water: 0.4,
            pigment: [0.3, 0.0, 0.0, 0.0],
        };
        let mut load = BrushLoad::from_chambers(dirty_tip, BrushLoad::standard(1).belly());
        load.take_pigment(1, 1.0);
        assert_eq!(load.tip().water, 0.4);
        assert_eq!(load.tip().pigment, [0.3, 1.0, 0.0, 0.0]);
        assert_eq!(load.pigment, [0.0, 2.0, 0.0, 0.0]);
        load.wash();
        assert_eq!(load, BrushLoad::empty());
        assert_eq!(load.tip, None);
    }

    #[test]
    fn json_without_tip_reads_as_uniform() {
        let load: BrushLoad =
            serde_json::from_str(r#"{"water":1.0,"pigment":[0.0,1.0,0.0,0.0]}"#).unwrap();
        assert_eq!(load, BrushLoad::standard(1));
        assert_eq!(load.tip(), load.belly());
        assert!(!serde_json::to_string(&load).unwrap().contains("tip"));
    }

    #[test]
    fn brush_clock_accumulates_and_caps() {
        let mut clock = BrushClock::default();
        clock.tick(30);
        assert!((clock.take() - 0.5).abs() < 1e-6);
        assert_eq!(clock.take(), 0.0);
        clock.tick(1000);
        assert!((clock.take() - BrushClock::MAX_TICKS as f32 / 60.0).abs() < 1e-6);
    }
}
