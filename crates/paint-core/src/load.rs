//! 筆の中身(含んでいる水と顔料)。
//!
//! 単位は「標準の1回分」: 水 1 = 満タン、顔料 1 = 満タンの水に色1回分を溶かした量。濃さ = 顔料の合計 ÷ 水。
//!
//! 中身の正典は GPU の筆バッファ([`BrushState`])。splat.wgsl が紙との受け渡し量を集計し、
//! brush.wgsl がフレームの最後に中身へ反映する。CPU は [`BrushFrame`] で置き換えと予測を渡し、
//! 読み戻した中身を表示と次の操作の起点に使う。

use crate::sim::{SimParams, Splat};
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

/// 色スウォッチを押した瞬間に足す顔料(標準の1回分)
pub const TAKE_DOSE: f32 = 1.0;
/// 色スウォッチを押し続けている間に足す顔料(1秒あたり)
pub const TAKE_RATE: f32 = 1.0;
/// 色を取ったときに入れる水の下限。水 0 の筆は乾いた紙に色を出せないため
pub const TAKE_MIN_WATER: f32 = WIPE_MIN_WATER;
/// 筆が含める顔料の上限(標準の4回分)
pub const PIGMENT_MAX: f32 = 4.0;
/// 水スウォッチを押した瞬間に残る顔料の割合
pub const DIP_KEEP: f32 = 0.5;
/// 水に浸している間に顔料が抜ける時定数(秒)
pub const DIP_TAU: f32 = 0.25;
/// 拭うボタンを押した瞬間に残る水の割合
pub const WIPE_KEEP: f32 = 0.5;
/// 拭っている間に水が抜ける時定数(秒)
pub const WIPE_TAU: f32 = 0.5;
/// 拭って残る水の下限。これより乾かすと紙へほとんど出なくなり、濃さだけが際限なく上がるので止める
pub const WIPE_MIN_WATER: f32 = 0.1;
/// 顔料の合計がこれを下回ったら 0 に切る(水に浸し続ければ必ず透明になる)
pub const CLEAN_EPS: f32 = 0.02;
/// 水がこれ以下の室は、濃さ(顔料 ÷ 水)を 0 として表示する(ほぼ空の室で濃さが跳ねないように)
pub const FEED_MIN_WATER: f32 = 0.02;

/// 筆の1室(穂先または腹)の中身。水 1 = その室が満タン、顔料 1 = 満タンの水に標準の1回分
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

    /// 水がほぼ無いときは 0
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

    /// 合計は PIGMENT_MAX で頭打ち(比率を保って縮める)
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

/// 腹(`water` / `pigment`。穂先へ水を送る)と穂先(`tip`。紙と受け渡す)の2室。
/// 色を取る・水に浸す・洗うは両方の室に同じ操作をし、描いている間に穂先だけが腹と違ってくる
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

    /// 同じなら穂先は None にまとめる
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

    /// 次に置く色の濃さ(穂先)
    pub fn concentration(&self) -> f32 {
        self.tip().concentration()
    }

    fn each(&mut self, op: impl Fn(&mut Chamber)) {
        let (mut tip, mut belly) = (self.tip(), self.belly());
        op(&mut tip);
        op(&mut belly);
        *self = Self::from_chambers(tip, belly);
    }

    /// 水は変えない(TAKE_MIN_WATER より少なければそこまで入れる)
    pub fn take_pigment(&mut self, channel: u32, amount: f32) {
        self.each(|c| c.take_pigment(channel, amount));
    }

    /// `ratio` の合計は問わない(負は 0 扱い)。比がすべて 0 なら何もしない
    pub fn take_mix(&mut self, ratio: [f32; 4], amount: f32) {
        let sum: f32 = ratio.iter().map(|r| r.max(0.0)).sum();
        if sum <= 0.0 {
            return;
        }
        let total = amount.max(0.0);
        let add = ratio.map(|r| total * r.max(0.0) / sum);
        self.each(|c| c.add_pigment(add));
    }

    /// 減らしはしない
    pub fn fill_water_to(&mut self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        self.each(|c| c.water = c.water.max(level));
    }

    pub fn clear_pigment(&mut self) {
        self.each(|c| c.pigment = [0.0; 4]);
    }

    /// 水を満たし、顔料を keep の割合だけ残す。CLEAN_EPS 以下は 0 に切る
    pub fn dip_water(&mut self, keep: f32) {
        self.each(|c| c.dip_water(keep));
    }

    pub fn dip_keep(dt: f32) -> f32 {
        (-dt.max(0.0) / DIP_TAU).exp()
    }

    /// 水を keep の割合だけ残す。WIPE_MIN_WATER より下げない
    pub fn wipe(&mut self, keep: f32) {
        self.each(|c| c.wipe(keep));
    }

    pub fn wipe_keep(dt: f32) -> f32 {
        (-dt.max(0.0) / WIPE_TAU).exp()
    }

    pub fn wash(&mut self) {
        *self = Self::empty();
    }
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

/// 受け渡しの塊を切る、穂先の残りの予測の下限。予測がこれを下回る splat から新しい塊にする
pub const CHUNK_MIN_SCALE: f32 = 0.9;

/// 1フレームの受け渡しの塊の数の上限。使い切ったら残りの splat は最後の塊に入れる(予測はそのまま減っていく)
pub const MAX_BRUSH_CHUNKS: u32 = 16;

/// 1フレーム分の、GPU の筆の中身への指示。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushFrame {
    /// フレーム頭で中身をこれに置き換える(再生のストローク開始)
    pub set: Option<BrushLoad>,
    /// いまの受け渡しの塊でここまでに置いた splat で、穂先が最も減った場合に残る割合
    pub scale: f32,
    /// このフレームの受け渡しの塊の数(splat を1つも置いていなければ 0)
    pub chunks: u32,
    /// 腹から穂先へ補充する時間(秒。[`BrushClock`])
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
    /// それより前の予測は捨てる(補充の時間は残す)
    pub fn set_load(&mut self, load: BrushLoad) {
        *self = Self {
            set: Some(load),
            dt: self.dt,
            ..Self::default()
        };
    }

    /// 塗る筆の splat 列に「置く時点で穂先に残っている割合」の予測を載せ、受け渡しの塊に切る。
    /// 予測は乾いた紙・補充なし(穂先が最も減る場合)なので、塊の中で穂先に残っている以上を出すことはない。
    /// GPU は塊ごとに穂先を確定させてから次の塊を置くので、1フレームの splat が多くても後ろだけ水が細ることはない
    pub fn drag(&mut self, splats: &mut [Splat], params: &SimParams) {
        for s in splats {
            if self.chunks == 0 {
                self.chunks = 1;
            } else if self.scale < CHUNK_MIN_SCALE && self.chunks < MAX_BRUSH_CHUNKS {
                self.chunks += 1;
                self.scale = 1.0;
                s.chunk = 1.0;
            }
            s.scale = self.scale;
            self.scale *= 1.0 - params.brush_release_max(s.pressure);
        }
    }
}

/// 腹から穂先へ補充する時間を数える。brush パスは塗るツールで splat があるフレームにしか走らないので、
/// それ以外のフレーム(筆を上げている間など)の刻みも溜めておき、次に塗るフレームでまとめて渡す
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BrushClock {
    ticks: u32,
}

impl BrushClock {
    /// まとめて補充する時間の上限(刻み)。それ以上待っても穂先はほぼ揃っている
    pub const MAX_TICKS: u32 = 120;

    /// 1刻み = 1/60 秒
    pub fn tick(&mut self, ticks: u32) {
        self.ticks = self.ticks.saturating_add(ticks);
    }

    /// brush パスが走るフレームで呼ぶ。溜めた時間(秒)を返して 0 に戻す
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
    fn take_and_dip_change_concentration() {
        let mut load = BrushLoad::standard(1);
        load.take_pigment(1, 1.0);
        assert_eq!(load.concentration(), 2.0);
        load.dip_water(DIP_KEEP);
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
        load.wipe(WIPE_KEEP);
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
        load.wipe(WIPE_KEEP);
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
        load.take_pigment(1, 10.0);
        assert!((load.pigment_total() - PIGMENT_MAX).abs() < 1e-5);
        assert!(load.pigment[1] > load.pigment[0]);
    }

    /// いちばん濃い筆でも水を 1.2 秒ほど押し続ければ顔料はちょうど 0 になる
    #[test]
    fn long_dip_cleans_completely() {
        let mut load = BrushLoad::standard(0);
        load.take_pigment(0, 3.0);
        load.dip_water(DIP_KEEP);
        for _ in 0..72 {
            load.dip_water(BrushLoad::dip_keep(1.0 / 60.0));
        }
        assert_eq!(load.pigment, [0.0; 4]);
        assert_eq!(load.water, 1.0);
    }

    #[test]
    fn wipe_removes_water_and_keeps_pigment() {
        let mut load = BrushLoad::standard(1);
        load.wipe(WIPE_KEEP);
        assert_eq!(load.water, 0.5);
        assert_eq!(load.pigment, [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(load.concentration(), 2.0);
        for _ in 0..600 {
            load.wipe(BrushLoad::wipe_keep(1.0 / 60.0));
        }
        assert_eq!(load.water, WIPE_MIN_WATER);
        assert_eq!(load.pigment, [0.0, 1.0, 0.0, 0.0]);

        let mut empty = BrushLoad::empty();
        empty.wipe(WIPE_KEEP);
        assert_eq!(empty, BrushLoad::empty());
    }

    #[test]
    fn wash_empties_then_dip_gives_water_only() {
        let mut load = BrushLoad::standard(2);
        load.wash();
        assert_eq!(load, BrushLoad::empty());
        assert_eq!(load.concentration(), 0.0);
        load.dip_water(DIP_KEEP);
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
        let spacing = params.radius_at(1.0) * crate::sim::SPLAT_SPACING;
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
        let n = MAX_BRUSH_CHUNKS as usize;
        assert_eq!(frame.chunks, MAX_BRUSH_CHUNKS);
        for (i, s) in splats.iter().enumerate() {
            let head = (1..n).contains(&i);
            assert_eq!(s.chunk == 1.0, head, "{i}");
            if i < n {
                assert_eq!(s.scale, 1.0, "{i}");
            }
        }
        assert!(splats[n].scale < 1.0 && splats[39].scale < splats[n].scale);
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
    fn gpu_state_roundtrip() {
        let mut load = BrushLoad::standard(2);
        load.take_pigment(0, 0.5);
        assert_eq!(std::mem::size_of::<BrushState>(), 64);
        assert_eq!(BrushLoad::from(BrushState::from(load)), load);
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
