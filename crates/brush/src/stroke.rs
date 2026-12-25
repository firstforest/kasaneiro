//! ストローク → splat 列への変換と線画の手ぶれ補正。

use crate::load::BrushFrame;
use crate::splat::Splat;
use params::SimParams;

#[derive(Default)]
pub struct StrokeState {
    /// 直前のサンプル(位置, 筆圧)
    last: Option<([f32; 2], f32)>,
}

impl StrokeState {
    pub fn begin(&mut self) {
        self.last = None;
    }

    pub fn end(&mut self) {
        self.last = None;
    }

    /// pos はテクセル座標、spacing_at は筆圧 → サンプル間隔(テクセル)。
    /// 間隔は区間内の各地点の筆圧から決める。端点の筆圧1つで決めると、払いの区間の太い部分に
    /// 細い筆用の間隔で splat が詰まり、筆の中身を使い切って払いの先が薄く抜ける。
    pub fn add_motion(
        &mut self,
        pos: [f32; 2],
        pressure: f32,
        spacing_at: impl Fn(f32) -> f32,
        out: &mut Vec<Splat>,
    ) {
        let spacing = |p: f32| spacing_at(p).max(0.5);
        match self.last {
            None => {
                // 始点は方向が定まらないので初速なし
                out.push(Splat::new(pos, [0.0, 0.0], pressure));
                self.last = Some((pos, pressure));
            }
            Some((prev, prev_pressure)) => {
                let dx = pos[0] - prev[0];
                let dy = pos[1] - prev[1];
                let dist = (dx * dx + dy * dy).sqrt();
                if dist < spacing(prev_pressure).min(spacing(pressure)) {
                    // 間隔に満たない移動は溜めておき、次の点とまとめて補間する
                    return;
                }
                let dir = [dx / dist, dy / dist];
                let pressure_at = |t: f32| prev_pressure + (pressure - prev_pressure) * t;
                // その地点の筆圧の間隔で歩き、終点を越えた分は全体を縮めて最後の点を終点に合わせる
                let mut ts = Vec::new();
                let mut s = 0.0;
                while s < dist {
                    s += spacing(pressure_at(s / dist));
                    ts.push(s);
                }
                for t in ts {
                    let t = t / s;
                    out.push(Splat::new(
                        [prev[0] + dx * t, prev[1] + dy * t],
                        dir,
                        pressure_at(t),
                    ));
                }
                self.last = Some((pos, pressure));
            }
        }
    }
}

/// 水彩の筆の1ストローク。手描き・混色皿・記録の再生がすべてこれで splat を作るので、
/// 同じ入力点から同じ splat になる
#[derive(Default)]
pub struct WetStroke {
    state: StrokeState,
    /// 最後の入力点(位置, 筆圧)
    last: Option<([f32; 2], f32)>,
}

impl WetStroke {
    pub fn begin(&mut self) {
        *self = Self::default();
    }

    pub fn end(&mut self) {
        *self = Self::default();
    }

    /// 入力点を1つ足し、前の点からの splat を `out` に積む。`brush` は塗る筆のときだけ渡す
    /// (削り・消す・吸い取りは筆の中身を使わない)
    pub fn push(
        &mut self,
        pos: [f32; 2],
        pressure: f32,
        params: &SimParams,
        brush: Option<&mut BrushFrame>,
        out: &mut Vec<Splat>,
    ) {
        let start = out.len();
        // サンプル間隔は筆圧を反映した実効半径から(細い筆入れでも隙間を作らない)
        let spacing = |p| params.splat_spacing(params.brush_radius, p);
        self.state.add_motion(pos, pressure, spacing, out);
        if let Some(brush) = brush {
            brush.drag(&mut out[start..], params);
        }
        self.last = Some((pos, pressure));
    }

    /// 塗る筆を置いたまま動かさないフレームの splat を1つ積む(`Splat.feed` = 1。初速なし)。
    /// 筆と紙の受け渡しは動いているときと同じ式なので、紙と釣り合うまで色水が出続ける
    pub fn hold(&self, params: &SimParams, brush: &mut BrushFrame, out: &mut Vec<Splat>) {
        let Some((pos, pressure)) = self.last else {
            return;
        };
        let start = out.len();
        out.push(Splat::feed_at(pos, pressure));
        brush.drag(&mut out[start..], params);
    }
}

/// 平滑化した点として新しく採る最小の移動量(テクセル)。これより近い点は曲線の制御点にしない
/// (重なった制御点は centripetal Catmull-Rom の節点間隔を 0 にする)
const SMOOTH_MIN_STEP: f32 = 0.5;
/// 曲線補間で1区間を刻む長さ(テクセル)。この後 StrokeState が筆の間隔で引き直すので、
/// 曲線の形が折れ線に見えない程度に細かければよい
const SMOOTH_SUBDIV: f32 = 1.0;
/// ペンを離したとき、遅れているペン先を終点まで追わせる最大の歩数
const SMOOTH_CATCHUP_STEPS: usize = 64;

/// 1€ フィルタの速度の低域通過の割合(入力1点あたり)。生の移動ベクトルをこれで均してから
/// 大きさを速度とするので、往復する手の震えは打ち消し合い、速さとして数えない
const SMOOTH_SPEED_FOLLOW: f32 = 0.3;
/// `pen_smooth_speed` = 1 のときの 1€ フィルタの beta(遮断周波数の増分 [周期/入力点] ÷ 速度 [テクセル/入力点])
const SMOOTH_BETA_MAX: f32 = 0.4;

/// 線画の手ぶれ補正。生ポインタ点を 1€ フィルタ(入力1点 = 1刻み)で均し、centripetal
/// Catmull-Rom 曲線でつなぐ。筆圧も位置と同じだけ遅らせるので、離す直前の筆圧の落ち込みが線の終わりに来る。
/// 曲線は次の点が来てから前の区間を確定するので、表示は入力点1つ分遅れる。
/// 生ポインタ点だけから決まること(線画履歴の引き直しで同じ線になる)を崩さないこと。
pub struct LineSmoother {
    /// 速度 0 での遮断周波数 [周期/入力点]。None = 平滑化なし
    min_cutoff: Option<f32>,
    /// 遮断周波数が速度に比例して上がる割合
    beta: f32,
    /// 追いつき区間で細らせる量(0 = 細らせない / 1 = 終点で筆圧 0)
    tail: f32,
    /// 最後の生ポインタ点(ペンを離したとき、ここまで追いつく)
    last_raw: Option<([f32; 2], f32)>,
    smoothed: Option<([f32; 2], f32)>,
    /// 低域通過した生の移動ベクトル [テクセル/入力点]
    vel: [f32; 2],
    /// 曲線の制御点(位置, 筆圧)。最大4点。末尾2点の間が未確定の区間
    ctrl: Vec<([f32; 2], f32)>,
}

impl LineSmoother {
    /// strength: 速度 0 での均す強さ(0 = 曲線補間だけ / 1 = 強く均す。入力へ近づく割合が 1 − 0.9×strength)。
    /// speed: 速いほど均すのを弱める強さ(0 = 速度によらず strength のまま)。
    /// tail: ペンを離したあとの追いつき区間で細らせる量
    pub fn new(strength: f32, speed: f32, tail: f32) -> Self {
        let follow = 1.0 - 0.9 * strength.clamp(0.0, 1.0);
        // follow = 2πfc / (2πfc + 1) を fc について解く
        let min_cutoff = (follow < 1.0).then(|| follow / (std::f32::consts::TAU * (1.0 - follow)));
        Self {
            min_cutoff,
            beta: SMOOTH_BETA_MAX * speed.clamp(0.0, 1.0),
            tail: tail.clamp(0.0, 1.0),
            last_raw: None,
            smoothed: None,
            vel: [0.0; 2],
            ctrl: Vec::with_capacity(4),
        }
    }

    fn follow(&self) -> f32 {
        match self.min_cutoff {
            None => 1.0,
            Some(fc0) => {
                let w = std::f32::consts::TAU * (fc0 + self.beta * len2(self.vel));
                w / (w + 1.0)
            }
        }
    }

    fn step(&mut self, pos: [f32; 2], pressure: f32) -> ([f32; 2], f32) {
        let prev_raw = self.last_raw.map_or(pos, |(p, _)| p);
        let d = [pos[0] - prev_raw[0], pos[1] - prev_raw[1]];
        self.vel = lerp2(self.vel, d, SMOOTH_SPEED_FOLLOW);
        self.last_raw = Some((pos, pressure));
        let s = match self.smoothed {
            None => (pos, pressure),
            Some((sp, spr)) => {
                let a = self.follow();
                (lerp2(sp, pos, a), spr + (pressure - spr) * a)
            }
        };
        self.smoothed = Some(s);
        s
    }

    pub fn push(&mut self, pos: [f32; 2], pressure: f32, out: &mut Vec<([f32; 2], f32)>) {
        let (s, sp) = self.step(pos, pressure);
        self.add_ctrl(s, sp, out);
    }

    /// 遅れているペン先を終点まで追わせ(ペンが終点に止まっているものとして平滑化を続ける)、
    /// 追いつき区間は残りの距離に応じて `tail` の分だけ細らせる
    pub fn finish(&mut self, out: &mut Vec<([f32; 2], f32)>) {
        if let (Some((raw, pressure)), Some((s0, _))) = (self.last_raw, self.smoothed) {
            let lag = dist2(s0, raw);
            let tail = self.tail;
            let taper = move |s: [f32; 2]| {
                if lag < SMOOTH_MIN_STEP {
                    1.0
                } else {
                    1.0 - tail * (1.0 - dist2(s, raw) / lag)
                }
            };
            let mut last = (s0, pressure);
            for _ in 0..SMOOTH_CATCHUP_STEPS {
                if dist2(last.0, raw) < SMOOTH_MIN_STEP {
                    break;
                }
                last = self.step(raw, pressure);
                self.add_ctrl(last.0, last.1 * taper(last.0), out);
            }
            let end = (raw, last.1 * taper(raw));
            // 終点が直前の制御点に近すぎるときは、まだ確定していないその制御点を終点に置き換える
            // (捨てると終点の位置と筆圧に届かない)
            let n = self.ctrl.len();
            if n >= 2 && dist2(self.ctrl[n - 1].0, raw) < SMOOTH_MIN_STEP {
                self.ctrl[n - 1] = end;
            } else {
                self.add_ctrl(end.0, end.1, out);
            }
        }
        let n = self.ctrl.len();
        if n >= 2 {
            let p0 = if n >= 3 {
                self.ctrl[n - 3]
            } else {
                self.ctrl[n - 2]
            };
            let (p1, p2) = (self.ctrl[n - 2], self.ctrl[n - 1]);
            emit_segment(p0, p1, p2, p2, out);
        }
        self.last_raw = None;
        self.smoothed = None;
        self.vel = [0.0; 2];
        self.ctrl.clear();
    }

    fn add_ctrl(&mut self, pos: [f32; 2], pressure: f32, out: &mut Vec<([f32; 2], f32)>) {
        match self.ctrl.last() {
            None => out.push((pos, pressure)),
            Some(&(last, _)) if dist2(last, pos) < SMOOTH_MIN_STEP => return,
            Some(_) => {}
        }
        self.ctrl.push((pos, pressure));
        match self.ctrl.len() {
            3 => emit_segment(self.ctrl[0], self.ctrl[0], self.ctrl[1], self.ctrl[2], out),
            4 => {
                emit_segment(self.ctrl[0], self.ctrl[1], self.ctrl[2], self.ctrl[3], out);
                self.ctrl.remove(0);
            }
            _ => {}
        }
    }
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn len2(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

/// p1 → p2 の区間を centripetal Catmull-Rom で刻み、p1 を除いて p2 までを out に積む。
/// 筆圧は p1 → p2 で線形。端の区間で隣の点が無い(p0 == p1 / p3 == p2)ときは、
/// 区間を折り返した点を隣とする(節点間隔が 0 にならず、端で曲線が直線に寄る)
fn emit_segment(
    p0: ([f32; 2], f32),
    p1: ([f32; 2], f32),
    p2: ([f32; 2], f32),
    p3: ([f32; 2], f32),
    out: &mut Vec<([f32; 2], f32)>,
) {
    let (a, b) = (p1.0, p2.0);
    let len = dist2(a, b);
    let p0 = if dist2(p0.0, a) < 1e-4 {
        lerp2(a, b, -1.0)
    } else {
        p0.0
    };
    let p3 = if dist2(p3.0, b) < 1e-4 {
        lerp2(b, a, -1.0)
    } else {
        p3.0
    };
    let t1 = dist2(p0, a).sqrt();
    let t2 = t1 + len.sqrt();
    let t3 = t2 + dist2(b, p3).sqrt();
    let n = ((len / SMOOTH_SUBDIV).ceil() as usize).clamp(1, 256);
    for i in 1..=n {
        let u = i as f32 / n as f32;
        let t = t1 + (t2 - t1) * u;
        let pos = if i == n {
            b
        } else {
            let a1 = lerp2(p0, a, t / t1);
            let a2 = lerp2(a, b, (t - t1) / (t2 - t1));
            let a3 = lerp2(b, p3, (t - t2) / (t3 - t2));
            let b1 = lerp2(a1, a2, t / t2);
            let b2 = lerp2(a2, a3, (t - t1) / (t3 - t1));
            lerp2(b1, b2, (t - t1) / (t2 - t1))
        };
        out.push((pos, p1.1 + (p2.1 - p1.1) * u));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wet_stroke_holds_at_last_point_until_lifted() {
        let params = SimParams::default();
        let mut brush = BrushFrame::default();
        let mut out = Vec::new();
        let mut stroke = WetStroke::default();
        stroke.hold(&params, &mut brush, &mut out);
        assert!(out.is_empty());
        stroke.begin();
        stroke.push([10.0, 10.0], 0.5, &params, Some(&mut brush), &mut out);
        out.clear();
        stroke.hold(&params, &mut brush, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].pos, out[0].feed), ([10.0, 10.0], 1.0));
        stroke.end();
        out.clear();
        stroke.hold(&params, &mut brush, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn wet_stroke_uses_brush_load_only_when_given() {
        let params = SimParams::default();
        let mut brush = BrushFrame::default();
        let mut out = Vec::new();
        let mut stroke = WetStroke::default();
        stroke.push([10.0, 10.0], 1.0, &params, None, &mut out);
        assert_eq!(brush, BrushFrame::default());
        stroke.push([60.0, 10.0], 1.0, &params, Some(&mut brush), &mut out);
        assert!(brush.scale < 1.0 || brush.chunks > 1);
    }

    #[test]
    fn pressure_interpolates() {
        let mut stroke = StrokeState::default();
        let mut out = Vec::new();
        stroke.add_motion([0.0, 0.0], 0.0, |_| 1.0, &mut out);
        stroke.add_motion([4.0, 0.0], 1.0, |_| 1.0, &mut out);
        assert_eq!(out.len(), 5); // 始点 + 補間4点
        assert_eq!(out[0].pressure, 0.0);
        assert_eq!(out.last().unwrap().pressure, 1.0);
        for pair in out.windows(2) {
            assert!(pair[0].pressure <= pair[1].pressure, "単調増加でない");
        }
    }

    #[test]
    fn spacing_follows_pressure_within_segment() {
        let spacing_at = |p: f32| (40.0 * p).max(4.0) * 0.25;
        let mut stroke = StrokeState::default();
        let mut out = Vec::new();
        stroke.add_motion([0.0, 0.0], 1.0, spacing_at, &mut out);
        stroke.add_motion([100.0, 0.0], 0.0, spacing_at, &mut out);
        let last = out.last().unwrap();
        assert!((last.pos[0] - 100.0).abs() < 1e-3);
        assert!(last.pressure.abs() < 1e-6);
        for pair in out.windows(2) {
            let gap = pair[1].pos[0] - pair[0].pos[0];
            assert!(
                gap > 0.0 && gap <= spacing_at(pair[0].pressure) + 1e-3,
                "gap {gap}"
            );
        }
        let thick = out.iter().filter(|s| s.pressure > 0.5).count();
        let thin = out.iter().filter(|s| s.pressure <= 0.5).count();
        assert!(thick < thin, "{thick} vs {thin}");
        // 終点の筆圧(細い筆)の間隔で区間全体を埋めた場合(100 本)より十分少ない
        assert!(out.len() < 60, "{} splats", out.len());
    }

    fn smooth_all(strength: f32, pts: &[([f32; 2], f32)]) -> Vec<([f32; 2], f32)> {
        let mut sm = LineSmoother::new(strength, 0.0, 0.0);
        let mut out = Vec::new();
        for &(p, pr) in pts {
            sm.push(p, pr, &mut out);
        }
        sm.finish(&mut out);
        out
    }

    #[test]
    fn smoother_passes_through_points_without_strength() {
        let pts = [
            ([0.0, 0.0], 0.2),
            ([10.0, 0.0], 0.5),
            ([10.0, 10.0], 0.8),
            ([0.0, 10.0], 1.0),
        ];
        let out = smooth_all(0.0, &pts);
        assert_eq!(out.first().unwrap().0, [0.0, 0.0]);
        assert_eq!(out.last().unwrap().0, [0.0, 10.0]);
        for (p, _) in &pts {
            assert!(
                out.iter().any(|(q, _)| dist2(*p, *q) < 1e-3),
                "{p:?} を通らない"
            );
        }
        for w in out.windows(2) {
            assert!(dist2(w[0].0, w[1].0) <= SMOOTH_SUBDIV * 1.6, "{:?}", w);
        }
        assert!((out.last().unwrap().1 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn smoother_damps_jitter_and_reaches_end() {
        let pts: Vec<_> = (0..60)
            .map(|i| ([i as f32 * 2.0, if i % 2 == 0 { 1.5 } else { -1.5 }], 1.0))
            .collect();
        let swing = |out: &[([f32; 2], f32)]| {
            out.iter()
                .filter(|(p, _)| p[0] > 20.0 && p[0] < 100.0)
                .map(|(p, _)| p[1].abs())
                .fold(0.0f32, f32::max)
        };
        let raw = smooth_all(0.0, &pts);
        let smooth = smooth_all(0.8, &pts);
        assert!(
            swing(&smooth) < swing(&raw) * 0.5,
            "{} vs {}",
            swing(&smooth),
            swing(&raw)
        );
        assert_eq!(smooth.last().unwrap().0, pts.last().unwrap().0);
    }

    #[test]
    fn smoother_tap_and_determinism() {
        assert_eq!(
            smooth_all(0.5, &[([3.0, 4.0], 0.7)]),
            vec![([3.0, 4.0], 0.7)]
        );
        let pts: Vec<_> = (0..20)
            .map(|i| ([i as f32 * 3.0, (i as f32).sin() * 5.0], 0.5))
            .collect();
        assert_eq!(smooth_all(0.5, &pts), smooth_all(0.5, &pts));
    }

    /// 離す前に出ている点が生の最後の点からどれだけ遅れているか(テクセル)
    fn lag_before_finish(sm: &mut LineSmoother, pts: &[([f32; 2], f32)]) -> f32 {
        let mut out = Vec::new();
        for &(p, pr) in pts {
            sm.push(p, pr, &mut out);
        }
        dist2(out.last().unwrap().0, pts.last().unwrap().0)
    }

    #[test]
    fn smoother_speed_reduces_lag_on_fast_strokes() {
        let line =
            |step: f32| -> Vec<_> { (0..40).map(|i| ([i as f32 * step, 0.0], 1.0)).collect() };
        let fast = line(6.0);
        let lag_plain = lag_before_finish(&mut LineSmoother::new(0.8, 0.0, 0.0), &fast);
        let lag_speed = lag_before_finish(&mut LineSmoother::new(0.8, 1.0, 0.0), &fast);
        assert!(lag_speed < lag_plain * 0.3, "{lag_speed} vs {lag_plain}");
    }

    #[test]
    fn smoother_speed_still_damps_jitter() {
        let pts: Vec<_> = (0..120)
            .map(|i| ([i as f32 * 0.5, if i % 2 == 0 { 1.5 } else { -1.5 }], 1.0))
            .collect();
        let mut sm = LineSmoother::new(0.8, 0.3, 0.0);
        let mut out = Vec::new();
        for &(p, pr) in &pts {
            sm.push(p, pr, &mut out);
        }
        sm.finish(&mut out);
        let swing = out
            .iter()
            .filter(|(p, _)| p[0] > 10.0 && p[0] < 50.0)
            .map(|(p, _)| p[1].abs())
            .fold(0.0f32, f32::max);
        assert!(swing < 0.6, "swing {swing}");
    }

    #[test]
    fn smoother_tail_tapers_catchup() {
        let pts: Vec<_> = (0..30).map(|i| ([i as f32 * 10.0, 0.0], 1.0)).collect();
        let run = |tail: f32| {
            let mut sm = LineSmoother::new(0.6, 0.0, tail);
            let mut out = Vec::new();
            for &(p, pr) in &pts {
                sm.push(p, pr, &mut out);
            }
            let n = out.len();
            sm.finish(&mut out);
            (n, out)
        };
        let (n, out) = run(1.0);
        assert_eq!(out.last().unwrap().0, pts.last().unwrap().0);
        assert!(out.last().unwrap().1 < 1e-6);
        let tail = &out[n..];
        assert!(dist2(tail[0].0, tail.last().unwrap().0) > 10.0);
        for w in tail.windows(2) {
            assert!(w[1].1 <= w[0].1 + 1e-5, "{w:?}");
        }
        let (_, out) = run(0.0);
        assert!((out.last().unwrap().1 - 1.0).abs() < 1e-5);
    }

    #[test]
    fn smoother_delays_pressure_with_position() {
        let pts: Vec<_> = (0..30)
            .map(|i| ([i as f32 * 5.0, 0.0], if i < 27 { 1.0 } else { 0.0 }))
            .collect();
        let mut sm = LineSmoother::new(0.6, 0.0, 0.0);
        let mut out = Vec::new();
        for &(p, pr) in &pts {
            sm.push(p, pr, &mut out);
        }
        assert!(out.last().unwrap().1 > 0.1, "{:?}", out.last());
        sm.finish(&mut out);
        assert!(out.last().unwrap().1 < 0.05);
    }
}
